//! What the gateway answers when a person decides a Mission proposal.

use serde::{Deserialize, Serialize};

/// The body of an approval; it may be left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionProposalApprove {
    /// File the Mission although placement found nowhere it could run. Absent or `false`
    /// refuses the approval with placement's reasons; `true` files it, and the override is
    /// audited and reported in the answer.
    #[serde(default)]
    pub allow_unplaceable: bool,
}

/// The outcome of approving or rejecting a Mission proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionProposalDecision {
    /// The Operation the proposal belongs to.
    pub operation_id: String,
    /// The proposal.
    pub proposal_id: String,
    /// The Mission an approval filed; `None` for a rejection.
    pub mission_id: Option<String>,
    /// The handle the filed Mission is shown by; `None` for a rejection.
    pub handle: Option<String>,
    /// `queued` after an approval, `rejected` after a rejection.
    pub state: String,
    /// Set when the approval overrode placement: why the Mission could not be placed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unplaceable: Option<String>,
}
