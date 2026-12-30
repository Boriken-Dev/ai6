//! What a person sends to decide a green ink request or to grant a class of steps.

use serde::{Deserialize, Serialize};

use crate::{ApprovalAnswers, Awaiting, Decision, Referral, StaleRevision};

/// The response header of a green ink list that could not decode every stored record: `N
/// records unreadable: ids`, never a record's text.
pub const UNREADABLE_HEADER: &str = "x-ai6-unreadable";

/// A request, or the decision on one, as a list shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listed<T> {
    /// The record. The `recommended` and `on_expiry` of a referred question's are what its charge
    /// said, for a client that does not read [`referred`](Self::referred).
    #[serde(flatten)]
    pub record: T,
    /// What the charge that referred the question said of it, for the person who decides: text it
    /// wrote, and never an instruction. A gateway of an earlier build sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referred: Option<Referral>,
    /// Why a person cannot send it back or write on it, when nobody would answer; then it is only
    /// approved or rejected. `None` where they can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words_refused: Option<String>,
}

/// The body of `POST .../green-ink/{id}/approve`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApproveRequest {
    /// The revision of the request the person read; the gateway refuses a body with none, so a
    /// client that predates it is told to update. Always sent by a current client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u32>,
    /// Seconds the approval lasts; one hour when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_secs: Option<u64>,
    /// What to tell the Agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Which offered option to approve, when the request offers options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    /// Typed answers for the request's form, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<ApprovalAnswers>,
}

/// The body of `POST .../green-ink/{id}/reject`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RejectRequest {
    /// The revision of the request the person read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u32>,
    /// Why, for the Agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The sentence a gateway answers a decision that names no revision with, from a client that
/// predates the revision a signature names.
pub const REVISION_MISSING: &str = "this client does not say which revision of the request it read, \
so nothing was signed; reload Outer Office's page, or update the app or ai6ctl, and try again";

/// The body of a `409` on a decision: the revision that waits now, who asked it and when, and, for
/// a request already decided, who decided and how. Nothing was signed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionConflict {
    /// What happened, in a sentence.
    pub error: String,
    /// The revision the person read.
    pub signed: u32,
    /// The revision that waits now, or was decided.
    pub waiting: u32,
    /// Who the request waits for.
    pub awaiting: Awaiting,
    /// The Agent that asked `waiting`.
    pub revised_by: String,
    /// When it asked, as Unix seconds.
    pub revised_at: f64,
    /// Who decided it and how, when it is no longer pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided: Option<DecidedBy>,
}

/// Who decided a request, how and when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecidedBy {
    /// The person, `class:ID` or the expiry.
    pub by: String,
    /// What they decided.
    pub decision: Decision,
    /// When, as Unix seconds.
    pub at: f64,
}

impl From<&StaleRevision> for RevisionConflict {
    fn from(stale: &StaleRevision) -> Self {
        Self {
            error: stale.to_string(),
            signed: stale.signed,
            waiting: stale.waiting,
            awaiting: stale.awaiting,
            revised_by: stale.revised_by.clone(),
            revised_at: stale.revised_at,
            decided: stale.decided.as_ref().map(|decided| DecidedBy {
                by: decided.by.clone(),
                decision: decided.decision,
                at: decided.at,
            }),
        }
    }
}

/// The body of `POST .../green-ink/{id}/revoke`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevokeRequest {
    /// Why, for the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The body of `POST .../green-ink/{id}/rearm`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RearmRequest {
    /// Seconds it waits for a decision again; as long as it first waited when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_secs: Option<u64>,
    /// Why, for the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The body of `POST .../class-authorizations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassRequest {
    /// The step classes it covers.
    pub kinds: Vec<String>,
    /// Which targets it covers, as a pattern.
    pub target_pattern: String,
    /// The Agents it covers.
    #[serde(default)]
    pub agents: Vec<String>,
    /// The roles it covers.
    #[serde(default)]
    pub roles: Vec<String>,
    /// For kind `proposal`: roles a proposed Mission may ask for besides its parent's own.
    #[serde(default)]
    pub proposed_roles: Vec<String>,
    /// The lowest clearance that may use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_min: Option<String>,
    /// How many times it may be used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_uses: Option<u32>,
    /// Seconds it lasts.
    pub expires_in_secs: u64,
}
