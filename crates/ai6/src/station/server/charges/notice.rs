//! A charge's notice or flag is one Report per subject.
//!
//! `notify_person` and `raise_flag` take an optional `subject`: the key of what the notice is
//! about. Left out it is derived from the kind, the scope and the condition the notice names, or,
//! with no condition, from the words of its title with the digits taken out, so "backlog reached
//! 98" and "backlog reached 99" are one subject. While a Report of the subject is open in the
//! scope, a new call updates it (its title and text now, how many times it was reported and when
//! last) instead of filing another; once it is assessed or closed, the next call files a new one.
//!
//! A notice that names no condition takes one from the turn it was filed in: the events that woke
//! the charge name the conditions AI6 tracks (a Station gone dark, a charge lapsed or failing, a
//! Source poll frozen), and when exactly one of them is what the notice is about, the notice is
//! tied to it and closes itself when it clears.

use super::super::{DaemonState, unix_now};
use crate::directorates::m::reports::ReportFiling;
use crate::directorates::registry::reports::{
    Report, ReportCondition, ReportFiler, ReportFilter, ReportScope, ReportState,
};

/// The kind of a Report that proposes a charge to a person, who applies or refuses it.
pub(in crate::station::server) const PROPOSAL_KIND: &str = "charge-proposal";

/// The kind of a Report that says an approval a person signed was not enacted.
pub(in crate::station::server) const NOT_ENACTED_KIND: &str = "approval-not-enacted";

/// The kind of the Report M files for a dark Station it healed or tried to; M closes it itself
/// when the Station checks in.
pub(in crate::station::server) const HEAL_KIND: &str = "station-dark";

/// The kinds of Report a charge files that it does not settle by looking again: a person decides
/// them, or the Station closes them. Its timer does not wake it for them.
pub(in crate::station::server) const SETTLED_ELSEWHERE: [&str; 3] =
    [PROPOSAL_KIND, NOT_ENACTED_KIND, HEAL_KIND];

/// What a charge says in a notice or a flag, beside the Report's own words.
#[derive(Debug, Default)]
pub(in crate::station::server) struct Notice {
    /// The Report's words and markings.
    pub(in crate::station::server) filing: ReportFiling,
    /// What it is about; derived when left out.
    pub(in crate::station::server) subject: Option<String>,
    /// The condition AI6 tracks that it is about, which closes it when it clears.
    pub(in crate::station::server) condition: Option<ReportCondition>,
}

impl Notice {
    /// A notice from the tool's arguments: `condition` is parsed, and refused when it is not one.
    pub(in crate::station::server) fn new(
        filing: ReportFiling,
        subject: Option<String>,
        condition: Option<&str>,
    ) -> Result<Self, String> {
        let condition = condition
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::parse)
            .transpose()?;
        let subject = subject
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());
        Ok(Self {
            filing,
            subject,
            condition,
        })
    }
}

/// What filing a notice did.
#[derive(Debug)]
pub(in crate::station::server) struct Placed {
    /// The Report's ID.
    pub(in crate::station::server) id: String,
    /// Its scope.
    pub(in crate::station::server) scope: String,
    /// Whether an open Report of the subject was updated rather than a new one filed.
    pub(in crate::station::server) updated: bool,
    /// How many times the subject was reported while this Report was open.
    pub(in crate::station::server) occurrences: u32,
    /// The subject it is kept under.
    pub(in crate::station::server) subject: String,
}

/// The key of a notice's subject: its kind, its scope and the condition it names, or its title's
/// words without digits when it names none.
pub(in crate::station::server) fn subject_of(
    kind: &str,
    scope: &ReportScope,
    condition: Option<&ReportCondition>,
    title: &str,
) -> String {
    match condition {
        Some(condition) => format!("{kind}|{scope}|{condition}"),
        None => {
            let words: Vec<String> = title
                .split(|c: char| !c.is_alphanumeric())
                .map(|word| {
                    word.chars()
                        .filter(|c| !c.is_ascii_digit())
                        .collect::<String>()
                        .to_lowercase()
                })
                .filter(|word| !word.is_empty())
                .collect();
            format!("{kind}|{scope}|{}", words.join(" "))
        }
    }
}

/// The one condition of `woken_by` that `words` (a notice's subject, title and text) are about:
/// the Station, charge or Source it names is named there. With none, or with several, no
/// condition: the notice stays tied to nothing rather than to a guess.
pub(in crate::station::server) fn about(
    woken_by: &[ReportCondition],
    words: &[&str],
) -> Option<ReportCondition> {
    let mut named = woken_by.iter().filter(|condition| {
        let entity = entity_of(condition);
        words.iter().any(|text| names(text, entity))
    });
    let first = named.next()?;
    named.next().is_none().then(|| first.clone())
}

/// The Station, charge or Source a condition is about.
fn entity_of(condition: &ReportCondition) -> &str {
    match condition {
        ReportCondition::StationDark { station }
        | ReportCondition::StationHealth { station, .. } => station,
        ReportCondition::ChargeLapsed { scope } | ReportCondition::ChargeFailed { scope } => scope,
        ReportCondition::SourcePollFrozen { source } => source,
    }
}

/// Whether `text` names `entity` as a whole word, case aside: a Station `a` is not in "away".
fn names(text: &str, entity: &str) -> bool {
    if entity.is_empty() {
        return false;
    }
    let (text, entity) = (text.to_lowercase(), entity.to_lowercase());
    let joins = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    text.match_indices(&entity).any(|(at, found)| {
        let before = text[..at].chars().next_back();
        let after = text[at + found.len()..].chars().next();
        !before.is_some_and(joins) && !after.is_some_and(joins)
    })
}

/// Files `notice` in `scope` as the charge `by` kept by `agent`, or updates the open Report of its
/// subject there. `audit` writes the audit record of the act, named for what it is about to do
/// (`filed` or `updated`) and the Report's ID; no record, no act. Blocks on the Registry.
pub(in crate::station::server) fn place(
    state: &DaemonState,
    scope: ReportScope,
    filer: ReportFiler,
    notice: Notice,
    audit: &dyn Fn(&str, &str) -> Result<(), String>,
) -> Result<Placed, String> {
    let now = unix_now();
    let Notice {
        filing,
        subject,
        condition,
    } = notice;
    let kind = filing.kind.clone().unwrap_or_else(|| "finding".to_owned());
    let condition = condition.or_else(|| {
        let ReportFiler::Charge { scope: who, .. } = &filer else {
            return None;
        };
        let woken_by = state.charges.get(who)?.woken_by();
        about(
            &woken_by,
            &[
                subject.as_deref().unwrap_or_default(),
                filing.title.as_str(),
                filing.text.as_str(),
            ],
        )
    });
    let subject =
        subject.unwrap_or_else(|| subject_of(&kind, &scope, condition.as_ref(), &filing.title));
    let held = state
        .intake
        .reports(
            &ReportFilter::all()
                .in_scope(scope.clone())
                .in_state(ReportState::Open),
        )
        .map_err(|error| format!("the open Reports were not read: {error}"))?
        .into_iter()
        .find(|report| {
            report.subject.as_deref() == Some(subject.as_str())
                && matches!(report.filer, ReportFiler::Charge { .. })
        });
    if let Some(held) = held {
        audit("updated", &held.id)?;
        let mut change = |report: &mut Report| {
            if report.state != ReportState::Open {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "the report is no longer open",
                ));
            }
            report.title.clone_from(&filing.title);
            report.text.clone_from(&filing.text);
            if let Some(severity) = filing
                .severity
                .as_deref()
                .and_then(|word| word.parse().ok())
            {
                report.severity = severity;
            }
            report.occurrences = report.occurrences.saturating_add(1);
            report.last_reported = Some(now);
            report.updated = now;
            if condition.is_some() {
                report.condition.clone_from(&condition);
            }
            Ok(())
        };
        let changed = state
            .intake
            .change_report(&held.id, &mut change)
            .map_err(|error| format!("the notice was not updated: {error}"))?;
        return Ok(Placed {
            id: changed.id,
            scope: changed.scope.to_string(),
            updated: true,
            occurrences: changed.occurrences,
            subject,
        });
    }
    let mut report = filing.into_report(
        scope,
        filer,
        [],
        now,
        &state.intake.limits().reports,
        &state
            .config
            .report_settings()
            .unwrap_or_else(|_| state.roster.settings().reports.clone()),
    )?;
    report.subject = Some(subject.clone());
    report.condition = condition;
    audit("filed", &report.id)?;
    state
        .intake
        .file_report(&report)
        .map_err(|error| format!("the notice was not filed: {error}"))?;
    Ok(Placed {
        id: report.id,
        scope: report.scope.to_string(),
        updated: false,
        occurrences: 1,
        subject,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_that_counts_up_is_one_subject() {
        let scope = ReportScope::M;
        let a = subject_of(
            "charge-notice",
            &scope,
            None,
            "Unassessed report backlog reached 98",
        );
        let b = subject_of(
            "charge-notice",
            &scope,
            None,
            "Unassessed report backlog reached 104",
        );
        assert_eq!(a, b);
        let other = subject_of("charge-notice", &scope, None, "Disk is falling on worker");
        assert_ne!(a, other);
    }

    #[test]
    fn a_condition_is_the_subject_whatever_the_words() {
        let scope = ReportScope::M;
        let condition: ReportCondition = "station-dark:worker".parse().unwrap();
        let a = subject_of("flag", &scope, Some(&condition), "Worker is dark");
        let b = subject_of(
            "flag",
            &scope,
            Some(&condition),
            "Still no word from worker",
        );
        assert_eq!(a, b);
    }

    fn event(detail: super::super::Detail) -> super::super::ChargeEvent {
        super::super::ChargeEvent::new("health", false, detail)
    }

    fn stuck(condition: &'static str, scope: &str) -> super::super::Detail {
        let stuck = super::super::area::Stuck {
            condition,
            since: 1.0,
            why: "it stopped".to_owned(),
            key: format!("stuck:{condition}:{scope}"),
            view: None,
            charge: Some(scope.to_owned()),
        };
        super::super::Detail::Stuck(super::super::area::stuck_detail(&stuck, 2.0))
    }

    #[test]
    fn the_events_of_a_wake_name_each_tracked_condition_they_carry_once() {
        use super::super::Detail;
        use super::super::detail::Health;
        let dark = || {
            event(Detail::Health(Health::StationDark {
                station: "worker".to_owned(),
                last_check_in: 1.0,
            }))
        };
        let frozen = event(Detail::Health(Health::SourcePollFrozen {
            source: "G/tracker".to_owned(),
            since: 1.0,
            why: "no answer".to_owned(),
            tool: "none",
        }));
        let lapsed = event(stuck("charge-lapsed", "station:worker"));
        let failing = event(stuck("charge-failing", "operation:G"));
        let other = event(stuck("charge-unclaimed", "station:late"));
        let named = super::super::woken_by(&[dark(), dark(), frozen, lapsed, failing, other]);
        let said: Vec<String> = named.iter().map(ToString::to_string).collect();
        assert_eq!(
            said,
            [
                "station-dark:worker",
                "source-poll-frozen:G/tracker",
                "charge-lapsed:station:worker",
                "charge-failed:operation:G"
            ]
        );
    }

    #[test]
    fn a_notice_takes_the_one_condition_it_is_about_and_nothing_when_that_is_unclear() {
        let table: [(&str, &[&str], Option<&str>); 9] = [
            (
                "station-dark:worker",
                &["Worker is dark", "no check-in"],
                Some("station-dark:worker"),
            ),
            (
                "charge-lapsed:station:worker",
                &["The charge", "station:worker lost its lease"],
                Some("charge-lapsed:station:worker"),
            ),
            (
                "charge-failed:operation:G",
                &["Charge operation:G keeps failing", ""],
                Some("charge-failed:operation:G"),
            ),
            (
                "source-poll-frozen:G/tracker",
                &["Poll", "The poll of G/tracker froze"],
                Some("source-poll-frozen:G/tracker"),
            ),
            (
                "station-health:worker:memory",
                &["Memory is low on worker", ""],
                Some("station-health:worker:memory"),
            ),
            // A Station that is not the one named, even when it begins with it.
            ("station-dark:a", &["Station away is dark", ""], None),
            // Not about any of them.
            (
                "station-dark:worker",
                &["Disk fell on the build host", ""],
                None,
            ),
            // Two of them named: not a guess.
            (
                "station-dark:worker",
                &["worker and edge are dark", ""],
                None,
            ),
            ("station-dark:worker", &["", ""], None),
        ];
        for (cause, words, expected) in table {
            let mut woken_by: Vec<ReportCondition> = vec![cause.parse().unwrap()];
            if words[0].contains("edge") {
                woken_by.push("station-dark:edge".parse().unwrap());
            }
            let found = about(&woken_by, words);
            assert_eq!(
                found.as_ref().map(ToString::to_string).as_deref(),
                expected,
                "{cause} {words:?}"
            );
        }
        // Two woke it: the one the notice names is its condition, and with neither named it has none.
        let both: Vec<ReportCondition> = ["station-dark:worker", "station-dark:edge"]
            .map(|text| text.parse().unwrap())
            .to_vec();
        assert_eq!(about(&both, &["Worker is dark", ""]), Some(both[0].clone()));
        assert_eq!(about(&both, &["Two Stations went dark at once", ""]), None);
        // A notice with no wake behind it names nothing.
        assert_eq!(about(&[], &["Worker is dark"]), None);
    }

    #[test]
    fn a_condition_is_one_of_the_tracked_ones() {
        for text in [
            "station-dark:a",
            "charge-lapsed:operation:G",
            "charge-failed:station:a",
            "source-poll-frozen:G/tracker",
            "station-health:a:memory",
            "station-health:a:degraded:library",
        ] {
            let parsed: ReportCondition = text.parse().unwrap();
            assert_eq!(parsed.to_string(), text);
        }
        for text in [
            "",
            "disk",
            "station-health:a:disk",
            "station-dark:",
            "bogus:x",
        ] {
            assert!(text.parse::<ReportCondition>().is_err(), "{text}");
        }
    }
}
