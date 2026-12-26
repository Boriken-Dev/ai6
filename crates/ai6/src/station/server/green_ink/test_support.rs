//! Test doubles and helpers used by the tests of several modules.

use super::*;
use std::path::Path as FsPath;
use std::sync::atomic::Ordering;
use std::time::Duration;
use super::super::tests::{
    RECORDED_MESSAGES, RECORDED_RESUMES, start_mission_by_id, test_state, wait_for_state,
};
use crate::directorates::registry::approvals::{ClassAuthorization, Ruling};
use crate::directorates::registry::mission_issues::LinkState;

/// 007 runs on the recording mock, which reports its Run blocked at once and then stays
/// quiet; its Watchdog stalls a quiet Run after 5 seconds, long enough for a
/// loaded Windows runner to make the MCP tool call before it.
pub(super) const AGENTS: &str = "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n\
                          [agent.007.limits]\nstall_timeout = 5\n\
                          [agent.desk]\nhandler = \"mock-recorder\"\nclearance = \"desk\"\n";

/// A Station with one queued Mission of a unique ID for Agent 007 of Operation G.
pub(super) fn station(root: &FsPath, name: &str) -> (DaemonState, String) {
    station_with(root, name, AGENTS)
}

/// As [`station`], for steps a loaded machine may take longer over than the Watchdog waits.
pub(super) fn patient_station(root: &FsPath, name: &str) -> (DaemonState, String) {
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

pub(super) async fn call_tool(
    state: &DaemonState,
    mission_id: &str,
    arguments: serde_json::Value,
) -> String {
    call_named(state, mission_id, "request_approval", arguments).await
}

pub(super) async fn call_named(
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

pub(super) fn push_main(key: &str) -> serde_json::Value {
    serde_json::json!({
        "kind": "push",
        "target": "origin:refs/heads/main",
        "reason": "the release branch is green",
        "idempotency_key": key,
    })
}

pub(super) fn mission(state: &DaemonState, mission_id: &str) -> Mission {
    state
        .missions
        .lock()
        .unwrap()
        .get(mission_id)
        .cloned()
        .unwrap()
}

pub(super) fn now(state: &DaemonState) -> f64 {
    state.clock.now() as f64
}

pub(super) fn recorded_about(request_id: &str) -> Vec<(String, String)> {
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
pub(super) async fn is_told(request_id: &str, words: &str) -> bool {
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
pub(super) struct StopAtEnd(pub(super) DaemonState);

impl Drop for StopAtEnd {
    fn drop(&mut self) {
        self.0.stopping.store(true, Ordering::Release);
    }
}

pub(super) fn asked(mission_id: &str, agent: &str, kind: &str, target: &str) -> Asked {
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

pub(super) fn link_issue(state: &DaemonState, mission_id: &str, item: &str, link_state: LinkState) {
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
