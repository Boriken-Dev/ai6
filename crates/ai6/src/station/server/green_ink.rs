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
use crate::directorates::registry::logbook::Severity;
use crate::directorates::registry::reports::ReportFiler;
use crate::directorates::registry::store::AuditRecord;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::{MissionId, RunId};
use coqui_acp_provider::{AgentEvent, AgentMessage, AgentSession};

pub(super) use self::checks::*;
pub(super) use self::classes::*;
pub(super) use self::delivery::*;
use self::questions::*;
mod classes;
mod delivery;
mod checks;
mod questions;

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
mod tests {
    use std::path::Path as FsPath;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use super::super::tests::{
        RECORDED_MESSAGES, RECORDED_RESUMES, start_mission_by_id, test_state, wait_for_state,
    };
    use super::*;
    use crate::directorates::registry::approvals::{ClassAuthorization, Ruling};
    use crate::directorates::registry::mission_issues::LinkState;

    /// 007 runs on the recording mock, which reports its Run blocked at once and then stays
    /// quiet; its Watchdog stalls a quiet Run after 5 seconds, long enough for a
    /// loaded Windows runner to make the MCP tool call before it.
    const AGENTS: &str = "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n\
                          [agent.007.limits]\nstall_timeout = 5\n\
                          [agent.desk]\nhandler = \"mock-recorder\"\nclearance = \"desk\"\n";

    /// A Station with one queued Mission of a unique ID for Agent 007 of Operation G.
    fn station(root: &FsPath, name: &str) -> (DaemonState, String) {
        station_with(root, name, AGENTS)
    }

    /// As [`station`], for steps a loaded machine may take longer over than the Watchdog waits.
    fn patient_station(root: &FsPath, name: &str) -> (DaemonState, String) {
        station_with(
            root,
            name,
            &AGENTS.replace("stall_timeout = 5", "stall_timeout = 600"),
        )
    }

    fn station_with(root: &FsPath, name: &str, agents: &str) -> (DaemonState, String) {
        let state = test_state(root, "", agents);
        let mission_id = format!("green-ink-{name}-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "release the work".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        (state, mission_id)
    }

    async fn call_tool(
        state: &DaemonState,
        mission_id: &str,
        arguments: serde_json::Value,
    ) -> String {
        call_named(state, mission_id, "request_approval", arguments).await
    }

    async fn call_named(
        state: &DaemonState,
        mission_id: &str,
        tool: &'static str,
        arguments: serde_json::Value,
    ) -> String {
        use rmcp::ServiceExt;
        use rmcp::model::{CallToolRequestParams, ContentBlock};
        use rmcp::transport::{
            StreamableHttpClientTransport,
            streamable_http_client::StreamableHttpClientTransportConfig,
        };
        let environment = state.runs.lock().unwrap()[mission_id].environment.clone();
        let transport = StreamableHttpClientTransport::with_client(
            crate::http::mcp_client(),
            StreamableHttpClientTransportConfig::with_uri(environment["AI6_CABLE_MCP_URL"].clone())
                .auth_header(environment["AI6_CABLE_MCP_TOKEN"].clone()),
        );
        let client = ().serve(transport).await.unwrap();
        let response = client
            .call_tool(
                CallToolRequestParams::new(tool)
                    .with_arguments(serde_json::from_value(arguments).unwrap()),
            )
            .await
            .unwrap();
        client.cancel().await.unwrap();
        let [ContentBlock::Text(text)] = response.content.as_slice() else {
            panic!("the tool answers one text block");
        };
        text.text.clone()
    }

    fn push_main(key: &str) -> serde_json::Value {
        serde_json::json!({
            "kind": "push",
            "target": "origin:refs/heads/main",
            "reason": "the release branch is green",
            "idempotency_key": key,
        })
    }

    fn mission(state: &DaemonState, mission_id: &str) -> Mission {
        state
            .missions
            .lock()
            .unwrap()
            .get(mission_id)
            .cloned()
            .unwrap()
    }

    fn now(state: &DaemonState) -> f64 {
        state.clock.now() as f64
    }

    fn recorded_about(request_id: &str) -> Vec<(String, String)> {
        RECORDED_MESSAGES
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, text)| text.contains(request_id))
            .cloned()
            .collect()
    }

    /// What the mock was told, waiting for it: a message reaches the harness on the ACP
    /// connection's thread, after `send_message` has returned.
    /// Whether a Run is told `words` about `request_id` within the time a message may take.
    async fn is_told(request_id: &str, words: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if recorded_about(request_id)
                .iter()
                .any(|(_, text)| text.contains(words))
            {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Stops a test's mock Run however the test ends: a Run waiting for green ink has its
    /// Watchdog paused, and its event pump would keep the test's runtime from closing.
    struct StopAtEnd(DaemonState);

    impl Drop for StopAtEnd {
        fn drop(&mut self) {
            self.0.stopping.store(true, Ordering::Release);
        }
    }

    fn asked(mission_id: &str, agent: &str, kind: &str, target: &str) -> Asked {
        Asked {
            operation: "G".to_owned(),
            mission: mission_id.to_owned(),
            run: "provider-id-direct".to_owned(),
            agent: agent.to_owned(),
            kind: kind.to_owned(),
            target: target.to_owned(),
            reason: "routine".to_owned(),
            links: Vec::new(),
            options: Vec::new(),
            form: None,
            recommended: None,
            on_expiry: None,
            idempotency_key: format!("{kind}-{target}"),
            exposed: false,
        }
    }

    fn link_issue(state: &DaemonState, mission_id: &str, item: &str, link_state: LinkState) {
        use crate::directorates::registry::mission_issues::{IssueLink, LinkRelation};
        state
            .intake
            .link_issue(&IssueLink {
                operation: "G".to_owned(),
                mission_id: mission_id.to_owned(),
                tracker: "gh".to_owned(),
                item: item.to_owned(),
                url: None,
                relation: LinkRelation::Related,
                state: link_state,
                linked_by: "m".to_owned(),
                linked_at: 1.0,
                status_comment: None,
                phase: None,
                snapshot: None,
                branch: None,
            })
            .unwrap();
    }
}
