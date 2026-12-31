//! Where a brief is in the Registry.

use std::fmt;
use std::str::FromStr;

/// Where a brief is. The words are what every store keeps and every answer says.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
#[serde(rename_all = "snake_case")]
#[map(rename_all = "snake_case")]
pub enum BriefState {
    /// Queued: a Station may claim it.
    New,
    /// Held by vetting until a person clears it.
    Held,
    /// A Station works on it.
    Claimed,
    /// Its Mission ended well.
    Done,
    /// Its Mission failed.
    Failed,
}

impl BriefState {
    /// Every state, furthest along first: a brief finished without a claim leaves its queued
    /// copy behind in the file Registry.
    pub const ALL: [Self; 5] = [
        Self::Done,
        Self::Failed,
        Self::Claimed,
        Self::Held,
        Self::New,
    ];

    /// The state's word: `new`, `held`, `claimed`, `done` or `failed`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Held => "held",
            Self::Claimed => "claimed",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    /// Whether the brief's Mission has ended.
    pub const fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }
}

impl fmt::Display for BriefState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A word that names no [`BriefState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnknownBriefState;

impl fmt::Display for UnknownBriefState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the state is none of new, held, claimed, done and failed")
    }
}

impl std::error::Error for UnknownBriefState {}

impl FromStr for BriefState {
    type Err = UnknownBriefState;

    fn from_str(word: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|state| state.as_str() == word)
            .ok_or(UnknownBriefState)
    }
}
