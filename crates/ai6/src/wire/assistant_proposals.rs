//! The bodies of `/v1/user/assistant/proposals`: what an assistant outside AI6 proposed through
//! `/v1/mcp`, which waits for the person to confirm it in Outer Office.

use serde::{Deserialize, Serialize};

use crate::wire::assistant_events::ProposalCard;

/// What kind of credential made a proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProposalOriginKind {
    /// A personal API key.
    Key,
    /// A session token.
    Session,
}

/// The key or session token an assistant proposed through. A proposal ends with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalOrigin {
    pub kind: ProposalOriginKind,
    /// The key's ID, or the session token's ID.
    pub id: String,
}

/// Where a proposal stands: the list shows `pending` and `expired`; a Confirm's answer may show
/// how it settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AssistantProposalStatus {
    /// It waits for the person.
    Pending,
    /// Its time was up before the person decided.
    Expired,
    /// The person confirmed it and the route made the change.
    Done,
    /// The person confirmed it and the route answered that it applied nothing.
    Held,
    /// The person confirmed it and the route refused or could not be asked.
    Failed,
}

/// A proposal that waits for the person, as the list shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantProposal {
    pub id: String,
    pub origin: ProposalOrigin,
    /// The card Confirm acts on: what it would do, read as the person.
    pub card: ProposalCard,
    /// Whether what the assistant read is marked exposed. An outside assistant carries no marks
    /// of its own, so every one of its proposals is treated as exposed.
    pub exposed: bool,
    pub status: AssistantProposalStatus,
    /// SHA-256 of what the card shows and what the preview read. Confirm carries it back, so a
    /// card the person has not seen is never confirmed.
    pub digest: String,
    /// Whether Confirm reads again the records the request acts on. When false, the card says
    /// "not re-checked at Confirm": only the card's own text is compared.
    pub rechecked: bool,
    /// Unix seconds.
    pub created_at: f64,
    /// Unix seconds; it is no longer confirmed after this.
    pub expires_at: f64,
}

/// The body of `POST /v1/user/assistant/proposals/{id}/confirm`: the digest of the card the
/// person was shown. A card that has changed since answers `changed` and runs nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalConfirm {
    pub digest: String,
}

/// What a Confirm came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, guatiao::Schema)]
#[serde(rename_all = "snake_case")]
#[map(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProposalConfirmStatus {
    /// The route ran and made the change.
    Done,
    /// The route ran and answered that it applied nothing (a preview).
    Held,
    /// The route ran and refused, or could not be asked.
    Failed,
    /// What confirming does is not what the card showed: nothing ran. The new card is in
    /// `proposal`; a second Confirm applies it.
    Changed,
}

/// The answer to `POST /v1/user/assistant/proposals/{id}/confirm`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalConfirmed {
    pub status: ProposalConfirmStatus,
    /// The proposal as it stands now: the new card when `changed`, the settled one otherwise.
    pub proposal: AssistantProposal,
    /// What AI6 answered, as data, or why nothing was done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// A new password the confirmed change made, shown once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

/// What a cancel did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalCancelled {
    /// The proposal that was withdrawn.
    pub id: String,
}
