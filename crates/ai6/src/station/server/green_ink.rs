//! The Station's side of green ink: an Agent's request reaches the Registry, its Mission
//! waits with the Watchdog paused, and the decision goes back to the Agent.
//!
//! Decisions are made elsewhere (Universal Exports writes them to the Registry), so the
//! scheduler looks for them: a decision reaches a live Run as a message, or resumes a
//! Run that ended its turn while it waited. A request nobody decides expires as refused; a
//! person may re-arm it, and the Mission waits for it again.

use crate::TimelineDetailKey;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use serde::Serialize;
use tokio::time::Instant;

use super::assessing::default_on_expiry;
use super::{
    DaemonState, ResumeMission, publish_lifecycle, queue_event, resume_mission, sync_run_record,
};
use crate::directorates::m::approvals::{
    ActionScope, GREEN_INK_REASON, GreenInkCoalesce, Requirement, SECRET_USE, StepRule,
    enact_on_expiry_refusal,
};
use crate::directorates::m::mission::{Mission, MissionState};
use crate::directorates::registry::agent_records::AgentOutcome;
use crate::directorates::registry::approvals::{
    Amendment, Approval, ApprovalAnswers, ApprovalForm, ApprovalLink, ApprovalOption,
    ApprovalRequest, ApprovalStatus, Awaiting, Decision, EXPIRY_SIGNER, OnExpiry, QUESTION_KIND,
    Rearming, Revising, ThreadKind, first_open_decision,
};
use crate::directorates::registry::assessments::{ENACTED_ACTION, PARKED_ACTION, RE_ASKED_ACTION};
use crate::directorates::registry::logbook::Severity;
use crate::directorates::registry::reports::ReportFiler;
use crate::directorates::registry::store::AuditRecord;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::{MissionId, RunId};
use coqui_acp_provider::{AgentEvent, AgentMessage, AgentSession};

pub(super) use self::checks::*;
pub(super) use self::classes::*;
pub(super) use self::delivery::*;
#[cfg(test)]
use self::test_support::*;
mod checks;
mod classes;
mod delivery;
mod questions;
#[cfg(test)]
mod test_support;

/// The event kind that reports a request waiting for green ink, and its decision.
pub(super) const GREEN_INK_EVENT: &str = "green_ink";

/// The timeline and event kind for green ink.
const TIMELINE_KIND: &str = "green_ink";

/// What an Agent asks for through `request_approval`.
pub(super) struct Asked {
    pub(super) operation: String,
    pub(super) mission: String,
    pub(super) run: String,
    pub(super) agent: String,
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) reason: String,
    pub(super) links: Vec<ApprovalLink>,
    pub(super) options: Vec<ApprovalOption>,
    pub(super) form: Option<ApprovalForm>,
    /// The ID of the option the Agent recommends.
    pub(super) recommended: Option<String>,
    /// What the Agent asks to happen if no one decides in time; the charge's default when absent.
    pub(super) on_expiry: Option<OnExpiry>,
    pub(super) idempotency_key: String,
    /// Whether the Run's exposure keeps it from class authorisations.
    pub(super) exposed: bool,
}

/// What an Agent asks a person through `ask_person`.
pub(super) struct AskPerson {
    pub(super) operation: String,
    pub(super) mission: String,
    pub(super) run: String,
    pub(super) agent: String,
    pub(super) title: String,
    pub(super) reason: String,
    pub(super) form: ApprovalForm,
    pub(super) idempotency_key: String,
}

/// The options of a `secret-use` request, by ID.
const USE_ONCE: &str = "once";
const USE_SESSION: &str = "session";

/// What a Run's secret tool asks a person to allow.
pub(super) struct UseAsked {
    pub(super) operation: String,
    pub(super) mission: String,
    pub(super) run: String,
    pub(super) agent: String,
    /// The step as the Operation's policy and the person's list see it: a short description of
    /// the action with the digest of the whole text.
    pub(super) target: String,
    /// The whole [`Approval`] as the person is shown it.
    pub(super) reason: String,
    /// How long the person has.
    pub(super) wait: std::time::Duration,
}

/// What the person decided on a `secret-use` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UseDecision {
    /// Allowed this once.
    Once,
    /// Allowed for the rest of the Run.
    Session,
    /// Refused, or not decided in time.
    Refused,
}

/// What `request_approval` or `ask_person` answers.
#[derive(Debug, Serialize)]
pub(super) struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) request_id: Option<String>,
    /// `approved`, `pending`, `rejected`, `expired`, `revoked` or `not_required`.
    pub(super) status: String,
    /// When an approval stops covering the step, or when a pending request expires.
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) message: Option<String>,
    /// The pending ID is a hold on the incident and cannot be bound to the requested write.
    #[serde(skip)]
    pub(super) different_step: bool,
    /// Which offered option was approved, when the request offered options.
    #[serde(skip_serializing_if = "Option::is_none")]
    option: Option<String>,
    /// Typed answers the person gave to the form, if decided.
    #[serde(skip_serializing_if = "Option::is_none")]
    answers: Option<ApprovalAnswers>,
}

/// A Run's way to ask its Station for green ink.
#[derive(Clone)]
pub(super) struct Desk {
    state: DaemonState,
}

impl Desk {
    pub(super) fn new(state: DaemonState) -> Self {
        Self { state }
    }
}

#[cfg(test)]
mod tests {}
