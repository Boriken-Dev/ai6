//! What the gateway answers when a person decides a Mission proposal.

use serde::{Deserialize, Serialize};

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
}
