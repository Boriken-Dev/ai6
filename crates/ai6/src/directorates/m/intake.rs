//! How an Operation's Source items become work: reported to a charge, or queued as briefs.
//!
//! By default a polled item is filed as a Report and its Operation's charge decides what it
//! becomes (a Mission, a duplicate, nothing, or later); with no charge Agent a person decides.
//! `direct` keeps the older path, where each item is queued as a brief by itself.
//!
//! ```toml
//! [operation.G]
//! intake = "direct"
//! ```

use serde::{Deserialize, Serialize};

use crate::station::settings_status::SettingsNotice;

/// Who decides what a Source's item becomes (Operation key `intake`).
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
#[serde(rename_all = "lowercase")]
#[map(rename_all = "lowercase")]
pub enum SourceIntake {
    /// The item is a Report. The Operation's charge decides what becomes a Mission, or a person
    /// does when the Operation has no charge Agent; nothing becomes one by itself.
    #[default]
    #[schema(label = "Report to the charge, which decides")]
    Charge,
    /// The item is queued as a brief at once, with no one deciding.
    #[schema(label = "Queue each item as a brief")]
    Direct,
}

impl SourceIntake {
    /// What `direct` changes from the default, as a notice for the log and the check-in.
    pub fn non_default(self) -> Option<SettingsNotice> {
        match self {
            Self::Charge => None,
            Self::Direct => Some(
                SettingsNotice::non_default("intake", "\"direct\"", "\"charge\"").detail(
                    "each Source item is queued as a brief with no charge or person deciding it first",
                ),
            ),
        }
    }
}

#[cfg(test)]
mod vocabulary_tests {
    use super::*;
    use ai6_diptel::{from_word, word_of};

    #[test]
    fn source_intake_vocabulary() {
        for (variant, word) in [
            (SourceIntake::Charge, "charge"),
            (SourceIntake::Direct, "direct"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<SourceIntake>(word), Some(variant));
        }
        assert_eq!(from_word::<SourceIntake>("unknown-word"), None);
    }
}
