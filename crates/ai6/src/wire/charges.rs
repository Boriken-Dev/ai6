//! What the gateway answers to a person's request on a charge.

use serde::{Deserialize, Serialize};

use crate::directorates::section_00::hub::HubFrame;

/// What a person sends a charge: `POST /v1/user/charges/{scope}/messages`, answered with a
/// [`WakeAnswer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeMessage {
    /// What they say.
    pub text: String,
}

/// A message of the person's that no turn has taken yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaitingMessage {
    /// Its ID, the `control` of the answer that took it.
    pub id: String,
    /// When they sent it, as Unix seconds.
    pub at: f64,
    /// What it says.
    pub text: String,
}

/// `GET /v1/user/charges/{scope}/conversation`: one page of what the person and the charge said to
/// each other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChargeConversation {
    /// The charge's scope.
    pub scope: String,
    /// The page's turns, oldest first, as the frames attaching to the Run shows them.
    pub frames: Vec<HubFrame>,
    /// The `before` that asks for the page before this one; absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<u64>,
    /// Their messages that wait for the charge's next Run, oldest first; on the newest page only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<WaitingMessage>,
    /// Why nothing takes them now; absent when nothing stops it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<WakeBlocked>,
}

/// The last thing a charge answered a person.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastMessage {
    /// When its turn ended, as Unix seconds.
    pub at: f64,
    /// The start of what it said, or how the turn ended when it said nothing.
    pub text: String,
}

/// The part of a charge's view that acknowledging reads: which charge it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChargeScope {
    /// The charge's scope.
    pub scope: String,
}

/// What came of a wake or restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeState {
    /// The Station that runs it takes it at its next check-in.
    Requested,
    /// One already waits, and answers this one.
    Pending,
    /// A turn is under way, and no second one was asked for.
    Running,
}

/// What a person's "run now" or restart came to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WakeAnswer {
    /// The charge's scope.
    pub scope: String,
    /// How it came out.
    pub state: WakeState,
    /// The ID of the wake that waits, for `requested` and `pending`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<String>,
    /// When the turn under way began, as Unix seconds, for `running`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_since: Option<f64>,
    /// Whether a Station holds the charge now: with none, the wake waits for one to claim it.
    pub held: bool,
    /// Why a wake that waits cannot be taken yet, the first true reason; absent when nothing stops
    /// it (the Station takes it at its next check-in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<WakeBlocked>,
}

impl WakeState {
    /// The wire spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Pending => "pending",
            Self::Running => "running",
        }
    }
}

/// Why a requested wake has not been taken, the first of these that is true. A client turns it
/// into words; the wire carries the reason and what it needs, never prose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum WakeBlocked {
    /// No Station holds the charge: none claimed it, so nothing takes the wake.
    NoStation,
    /// A Station held the charge and its lease lapsed; the wake waits for it or another to claim
    /// the charge again.
    LeaseLapsed {
        /// The Station whose lease lapsed.
        station: String,
        /// When it lapsed, as Unix seconds.
        expired_at: f64,
    },
    /// The charge's Agent cannot start a turn.
    AgentCannotStart {
        /// The Agent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// Why, in the Station's own words or what the roster lacks.
        why: String,
        /// When a failing charge may be woken again, as Unix seconds, when it is backing off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_after: Option<f64>,
    },
    /// The hour's turns are used up.
    TurnsUsed {
        /// Turns begun in the last hour.
        used: u64,
        /// The most it may begin in an hour.
        limit: u64,
        /// When the next turn may start, as Unix seconds.
        next_at: f64,
    },
}

/// Where a requested wake stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeStage {
    /// Asked for, and no Station has taken it.
    Waiting,
    /// A Station took it and began the turn it asked for.
    Started,
}

/// One wake a person or a tool asked for, as the charge's view lists it: the newest last.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WakeView {
    /// The wake's ID, the `control` of the answer that asked for it.
    pub id: String,
    /// Who asked.
    pub by: String,
    /// When they asked, as Unix seconds.
    pub at: f64,
    /// Whether it asks for a restart of the standing Run rather than only a turn.
    #[serde(default)]
    pub restart: bool,
    /// Where it stands.
    pub stage: WakeStage,
    /// When a Station took it, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<f64>,
    /// The Station that took it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_by: Option<String>,
    /// When the turn it started began, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_at: Option<f64>,
    /// The Run that turn took, once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// Why it has not been taken; only for a waiting wake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<WakeBlocked>,
}

impl WakeBlocked {
    /// The reason in words, for a command line or a page.
    pub fn describe(&self) -> String {
        match self {
            Self::NoStation => "no Station holds the charge".to_owned(),
            Self::LeaseLapsed { station, .. } => {
                format!("the lease of Station {station} has lapsed")
            }
            Self::AgentCannotStart { agent, why, .. } => match agent {
                Some(agent) => format!("its Agent {agent} cannot start: {why}"),
                None => format!("its Agent cannot start: {why}"),
            },
            Self::TurnsUsed {
                used,
                limit,
                next_at,
            } => format!(
                "the hour's turns are used ({used} of {limit}); the next may start at {}",
                super::times::moment(*next_at)
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One reason and its words, as the fixture Outer Office's test reads too says them.
    #[derive(Deserialize)]
    struct Said {
        wire: WakeBlocked,
        words: String,
    }

    #[test]
    fn a_blocked_wake_is_said_in_the_words_every_client_uses() {
        let said: Vec<Said> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/wake_blocked.json"
        )))
        .unwrap();
        for Said { wire, words } in &said {
            assert_eq!(&wire.describe(), words);
        }
        let reasons: std::collections::HashSet<_> = said
            .iter()
            .map(|said| std::mem::discriminant(&said.wire))
            .collect();
        assert_eq!(reasons.len(), 4, "every reason has its words here");
    }
}
