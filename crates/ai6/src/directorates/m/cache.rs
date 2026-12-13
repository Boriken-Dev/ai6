//! The `cache` record: how long each kind of Run asks its harness to keep the model's prompt
//! cache.
//!
//! A cache write costs more the longer it lives (on a subscription Claude Code's default is
//! the 1-hour write, 2 times the input price; the 5-minute one is 1.25 times), and pays back
//! only when a later request inside the lifetime reads it. So a one-shot Run asks for the short
//! lifetime and a conversation someone is active in asks for the long one. The values are
//! [`CacheLifetime`], coqui-acp's type; a handler with no control for it ignores the hint.

use std::time::Duration;

use coqui_acp_api::CacheLifetime;

/// One kind of Run, as the `cache` record and the usage ledger name it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CacheKind {
    /// A Mission's Run.
    Mission,
    /// A Run of a Sleeper's window.
    Sleeper,
    /// A Run reviewing a Mission's plan or output.
    Review,
    /// A charge's turn, or its triage Agent's.
    Charge,
    /// Moneypenny's conversation.
    Assistant,
}

impl CacheKind {
    /// The name in the usage ledger and in the `cache` record's keys.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mission => "mission",
            Self::Sleeper => "sleeper",
            Self::Review => "review",
            Self::Charge => "charge",
            Self::Assistant => "assistant",
        }
    }
}

/// The `cache` record: the lifetime each kind of Run asks for. An unset key is the built-in
/// default, which is the cheapest lifetime that fits the kind.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    guatiao_intake::Form,
)]
#[map(deny_unknown_fields)]
pub struct CacheRecord {
    /// A Mission's Run. Default: short (about five minutes). `default` leaves the harness's own
    /// choice, which on a subscription is one hour.
    #[schema(title = "A Mission's Run")]
    pub mission: Option<CacheLifetime>,
    /// A Run of a Sleeper's window. Default: short.
    #[schema(title = "A Sleeper's window")]
    pub sleeper: Option<CacheLifetime>,
    /// A review of a Mission's plan or output. Default: short.
    #[schema(title = "A review")]
    pub review: Option<CacheLifetime>,
    /// A charge's turn and its triage turn. Unset: the lifetime follows how often the charge
    /// wakes (`charge_long_from` and `charge_long_to`).
    #[schema(title = "A charge's turn")]
    pub charge: Option<CacheLifetime>,
    /// Moneypenny's conversation. Default: long (about an hour), since a person is waiting
    /// on it and writes again within the hour.
    #[schema(title = "Moneypenny")]
    pub assistant: Option<CacheLifetime>,
    /// A charge that wakes at least this often, in seconds, but not more often than
    /// `charge_long_to` allows, asks for the long cache: a second read inside the hour pays
    /// back its 2 times write. A charge that wakes more often reads the short cache on every
    /// turn. Default: 300.
    #[schema(
        title = "Long cache for a charge waking at least every",
        format = "seconds"
    )]
    pub charge_long_from: Option<crate::bounds::Seconds>,
    /// A charge that wakes less often than this, in seconds, writes a cache nothing reads
    /// inside the hour, so it asks for the short one. Default: 3300.
    #[schema(
        title = "Short cache again for a charge waking less often than",
        format = "seconds"
    )]
    pub charge_long_to: Option<crate::bounds::Seconds>,
}

impl CacheRecord {
    /// The built-in `charge_long_from`: the short cache lives about five minutes.
    pub const CHARGE_LONG_FROM: Duration = Duration::from_secs(300);
    /// The built-in `charge_long_to`: just inside the hour the long cache lives.
    pub const CHARGE_LONG_TO: Duration = Duration::from_secs(3_300);

    /// The lifetime a Run of `kind` asks for. `wake` is how often a charge wakes (`None` when
    /// it wakes only on events); it matters for [`CacheKind::Charge`] with no lifetime set.
    pub fn lifetime(&self, kind: CacheKind, wake: Option<Duration>) -> CacheLifetime {
        match kind {
            CacheKind::Mission => self.mission.unwrap_or(CacheLifetime::Short),
            CacheKind::Sleeper => self.sleeper.unwrap_or(CacheLifetime::Short),
            CacheKind::Review => self.review.unwrap_or(CacheLifetime::Short),
            CacheKind::Assistant => self.assistant.unwrap_or(CacheLifetime::Long),
            CacheKind::Charge => self.charge.unwrap_or_else(|| self.by_wake_interval(wake)),
        }
    }

    fn by_wake_interval(&self, wake: Option<Duration>) -> CacheLifetime {
        let from = self
            .charge_long_from
            .map_or(Self::CHARGE_LONG_FROM, |s| s.0);
        let to = self.charge_long_to.map_or(Self::CHARGE_LONG_TO, |s| s.0);
        match wake {
            Some(every) if every >= from && every <= to => CacheLifetime::Long,
            _ => CacheLifetime::Short,
        }
    }

    /// One line per key set looser than its built-in default, for the log when a record is
    /// applied: a longer lifetime than the kind's default costs more per write, and `off`
    /// loses the cache's saving. Nothing here reaches what a Run may do, so none is a trust
    /// weakening ([`TRUST_ROOT`](super::config::TRUST_ROOT) does not list this family).
    pub fn costlier_than_default(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for (kind, set, default) in [
            (CacheKind::Mission, self.mission, CacheLifetime::Short),
            (CacheKind::Sleeper, self.sleeper, CacheLifetime::Short),
            (CacheKind::Review, self.review, CacheLifetime::Short),
            (CacheKind::Charge, self.charge, CacheLifetime::Short),
        ] {
            if let Some(set) = set
                && set != default
            {
                lines.push(format!(
                    "cache.{} = {} (default {})",
                    kind.name(),
                    crate::directorates::section_00::agent::cache_lifetime_name(set),
                    crate::directorates::section_00::agent::cache_lifetime_name(default)
                ));
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::m::records::from_toml;

    fn secs(seconds: u64) -> Option<Duration> {
        Some(Duration::from_secs(seconds))
    }

    #[test]
    fn the_built_in_lifetimes_are_the_cheapest_that_fit_each_kind() {
        let record = CacheRecord::default();
        for kind in [CacheKind::Mission, CacheKind::Sleeper, CacheKind::Review] {
            assert_eq!(
                record.lifetime(kind, None),
                CacheLifetime::Short,
                "{kind:?}"
            );
        }
        assert_eq!(
            record.lifetime(CacheKind::Assistant, None),
            CacheLifetime::Long
        );
    }

    #[test]
    fn a_charge_follows_its_wake_interval() {
        let record = CacheRecord::default();
        for (wake, expected) in [
            (secs(60), CacheLifetime::Short),
            (secs(299), CacheLifetime::Short),
            (secs(300), CacheLifetime::Long),
            (secs(1_800), CacheLifetime::Long),
            (secs(3_300), CacheLifetime::Long),
            (secs(3_301), CacheLifetime::Short),
            (secs(3_600), CacheLifetime::Short),
            (None, CacheLifetime::Short),
        ] {
            assert_eq!(
                record.lifetime(CacheKind::Charge, wake),
                expected,
                "{wake:?}"
            );
        }
    }

    #[test]
    fn a_record_sets_each_kind_and_the_charge_thresholds() {
        let record: CacheRecord = from_toml(
            "mission = \"long\"\nreview = \"off\"\ncharge_long_from = 60\ncharge_long_to = 120\n",
        )
        .unwrap();
        assert_eq!(
            record.lifetime(CacheKind::Mission, None),
            CacheLifetime::Long
        );
        assert_eq!(record.lifetime(CacheKind::Review, None), CacheLifetime::Off);
        assert_eq!(
            record.lifetime(CacheKind::Sleeper, None),
            CacheLifetime::Short
        );
        assert_eq!(
            record.lifetime(CacheKind::Charge, secs(90)),
            CacheLifetime::Long
        );
        assert_eq!(
            record.lifetime(CacheKind::Charge, secs(200)),
            CacheLifetime::Short
        );
        let fixed: CacheRecord = from_toml("charge = \"default\"").unwrap();
        assert_eq!(
            fixed.lifetime(CacheKind::Charge, secs(90)),
            CacheLifetime::Default,
            "a set lifetime is used whatever the wake interval"
        );
    }

    #[test]
    fn an_unknown_lifetime_or_key_is_refused() {
        assert!(from_toml::<CacheRecord>("mission = \"forever\"").is_err());
        assert!(from_toml::<CacheRecord>("missions = \"short\"").is_err());
    }

    #[test]
    fn a_lifetime_other_than_the_default_is_reported() {
        assert!(CacheRecord::default().costlier_than_default().is_empty());
        let record: CacheRecord = from_toml("mission = \"long\"\nassistant = \"short\"").unwrap();
        assert_eq!(
            record.costlier_than_default(),
            ["cache.mission = long (default short)"]
        );
    }
}
