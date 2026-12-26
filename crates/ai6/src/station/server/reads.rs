//! The read endpoints a Station answers without a Mission: roles, handlers, providers, readiness.

use super::*;

/// Writes an `internal.read` audit record for a read of a Mission's data through the Station API
/// before the read is answered, and refuses the read when the record cannot be written (unless
/// `[api] audit_reads` is off). The record names the Mission's Operation, this Station and the
/// route's template, never a query or body.
pub(super) async fn audit_internal_read(
    State((served, template)): State<(reload::Served, &'static str)>,
    axum::extract::Path(params): axum::extract::Path<std::collections::HashMap<String, String>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    let state = served.0.current();
    if state.config.limits().api.audit_reads {
        let operation = params.get("mission_id").and_then(|mission_id| {
            state.missions.lock().ok().and_then(|missions| {
                missions
                    .get(mission_id)
                    .and_then(|m| m.operation_id.clone())
            })
        });
        // A Mission this Station does not know is answered as missing by the route itself:
        // nothing is read.
        if let Some(operation) = operation {
            let recorded = state.intake.record_audit(&AuditRecord {
                id: format!("internal-read-{}", uuid::Uuid::new_v4().simple()),
                actor: "station-api".to_owned(),
                action: "internal.read".to_owned(),
                operation,
                resource: Some(format!("station:{}", state.station_id)),
                target: template.to_owned(),
                at: state.clock.now() as f64,
            });
            if let Err(error) = recorded {
                tracing::error!(%error, "a read through the Station API was not audited");
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(crate::wire::refusal::Refusal {
                        error: Some("the read could not be audited".to_owned()),
                    }),
                )
                    .into_response();
            }
        }
    }
    next.run(request).await
}

pub(super) async fn list_agent_handlers(
    State(state): State<DaemonState>,
) -> Json<Vec<plugins::ProviderInfo>> {
    Json(state.plugins.handlers())
}

pub(super) async fn list_agent_roles(
    State(state): State<DaemonState>,
) -> Json<Vec<crate::directorates::m::roster::AgentRole>> {
    Json(state.roster.roles().cloned().collect())
}

#[cfg(feature = "publisher")]
pub(super) async fn publisher_health(State(state): State<DaemonState>) -> Json<publisher::Health> {
    Json(state.publisher.as_ref().map_or(
        publisher::Health {
            enabled: false,
            healthy: false,
            error: None,
            lost_terminal_bytes: 0,
            link: crate::station::gateway_link::LinkHealth::off(),
        },
        |publisher| publisher.health(),
    ))
}

/// `GET /ready`, open as `/healthz` is: 204 when the Registry takes this build's writes, 503 with
/// a short reason when it does not. `/healthz` stays liveness.
pub(super) async fn ready(State(state): State<DaemonState>) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    let state = state.current();
    let within = state.station.limits().api.ready_answer_life.0;
    let registry = state.intake.clone();
    let answer = tokio::task::spawn_blocking(move || registry.ready(within)).await;
    match answer {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(not_ready)) => {
            tracing::warn!(detail = %not_ready.detail, "this Station is not ready");
            (StatusCode::SERVICE_UNAVAILABLE, not_ready.kind.reason()).into_response()
        }
        Err(error) => {
            tracing::warn!(%error, "the readiness check did not finish");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                crate::NotReadyKind::Unanswered.reason(),
            )
                .into_response()
        }
    }
}

pub(super) async fn list_terminals(
    State(state): State<DaemonState>,
) -> Json<Vec<plugins::ProviderInfo>> {
    Json(state.plugins.terminals())
}

pub(super) async fn list_providers(
    State(state): State<DaemonState>,
) -> Json<Vec<crate::providers::ProviderEntry>> {
    Json(state.plugins.catalog())
}

pub(super) async fn plugin_scan_summary(
    State(state): State<DaemonState>,
) -> Json<plugins::PluginScanSummary> {
    Json(state.plugins.scan_summary().clone())
}

pub(super) async fn list_intake_briefs(
    State(state): State<DaemonState>,
) -> Result<Json<Vec<Brief>>, (StatusCode, String)> {
    state
        .intake
        .list_new()
        .map(Json)
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::super::tests::*;
    use super::super::*;
    use crate::Source;
    use crate::directorates::m::config::MemoryProvider;
    use crate::directorates::q::safehouse::{
        ChangeLog, SafeHouseInfo, SafeHouseProvider, SafeHouseRun,
    };
    use crate::directorates::q::secret_kind::testing::revoked_for;
    use crate::directorates::q::terminal::{ExitInfo, Terminal, TerminalRun};
    use crate::directorates::registry::cables::{
        CableAction, CableGrant, CablePolicy, CableScope, CableTarget,
    };
    use crate::directorates::registry::store::FileRegistry;
    use crate::directorates::section_00::agent::{AgentHandler, AgentResume, AgentStart};
    use crate::guatiao::library::{Object, ProviderError, Registry};
    use crate::guatiao::{FromValue, Provider, Status, ToValue, Value};
    use coqui_acp_api::{LimitHit, LimitKind, Spend, UsageReport};
    use std::collections::VecDeque;
    use std::fs;
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicI64;

    #[tokio::test]
    async fn intake_endpoint_lists_briefs_without_claiming_them() {
        let root = tempfile::tempdir().unwrap();
        let queue = root.path().join("new");
        fs::create_dir(&queue).unwrap();
        let path = queue.join("manual--brief-1.json");
        fs::write(&path, r#"{"title":"Inspect the operation","id":"brief-1"}"#).unwrap();
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(plugins::Plugins::scan(&[])),
            roster: Arc::new(Roster::default()),
            intake: Arc::new(FileRegistry::open(root.path())),
            missions: Arc::new(Mutex::new(MissionStore::default())),
            runs: Arc::new(Mutex::new(BTreeMap::new())),
            cables: no_op_cables(),
            station_id: "test".to_owned(),
            station: StationConfig::builder().terminal("mock-terminal").build(),
            transports: no_transports(),
            #[cfg(feature = "publisher")]
            publisher: None,
            starting: Arc::new(Mutex::new(BTreeSet::new())),
            max_concurrent_missions: DEFAULT_MAX_CONCURRENT_MISSIONS,
            watchdog: WatchdogConfig::default(),
            retry_after: Arc::new(Mutex::new(BTreeMap::new())),
            startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
            events: Arc::new(Mutex::new(BTreeMap::new())),
            event_ready: Arc::new(Notify::new()),
            stopping: Arc::new(AtomicBool::new(false)),
            event_pumps: Arc::new(Mutex::new(Vec::new())),
            clock: Clock::system(),
            vetting: Default::default(),
            models: Default::default(),
            usage_reads: Default::default(),
            failed_routes: Default::default(),
            capacity_seen: Default::default(),
            charges: Default::default(),
            hub: Default::default(),
            ledgers: Default::default(),
            fenced_noted: Default::default(),
            #[cfg(feature = "cables-mcp")]
            secret_runs: Default::default(),
        };

        let Json(briefs) = list_intake_briefs(State(state)).await.unwrap();

        assert_eq!(briefs.len(), 1);
        assert_eq!(briefs[0].key(), "manual--brief-1");
        assert!(path.is_file());
    }

    #[tokio::test]
    async fn mission_creation_resolves_station_and_agent_names_before_storing() {
        let scratch = tempfile::Builder::new()
            .prefix("ai6-server-roster-")
            .tempdir()
            .unwrap();
        let dir = scratch.path().to_path_buf();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("operations.toml"),
            "[operation.G]\nname = \"guatiao\"\nclearance = \"00\"\nroster = [\"JamesBond\", \"008\"]\n",
        )
        .unwrap();
        fs::write(
            dir.join("agents.toml"),
            "[role.plan]\npurpose = \"Plan work\"\npolicy = \"Follow the brief\"\n\n[agent.007]\naliases = [\"JamesBond\"]\nhandler = \"mock-agent\"\nclearance = \"00\"\nroles = [\"plan\"]\ntags = [\"rust\"]\npriority = 10\n\n[agent.008]\nhandler = \"mock-agent\"\nclearance = \"00\"\nroles = [\"plan\"]\ntags = [\"rust\"]\npriority = 20\n",
        )
        .unwrap();
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::read_dir(&dir).unwrap()),
            intake: Arc::new(FileRegistry::open(dir.join("registry"))),
            missions: Arc::new(Mutex::new(MissionStore::default())),
            runs: Arc::new(Mutex::new(BTreeMap::new())),
            cables: no_op_cables(),
            station_id: "test".to_owned(),
            station: StationConfig::builder().terminal("mock-terminal").build(),
            transports: no_transports(),
            #[cfg(feature = "publisher")]
            publisher: None,
            starting: Arc::new(Mutex::new(BTreeSet::new())),
            max_concurrent_missions: DEFAULT_MAX_CONCURRENT_MISSIONS,
            watchdog: WatchdogConfig::default(),
            retry_after: Arc::new(Mutex::new(BTreeMap::new())),
            startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
            events: Arc::new(Mutex::new(BTreeMap::new())),
            event_ready: Arc::new(Notify::new()),
            stopping: Arc::new(AtomicBool::new(false)),
            event_pumps: Arc::new(Mutex::new(Vec::new())),
            clock: Clock::system(),
            vetting: Default::default(),
            models: Default::default(),
            usage_reads: Default::default(),
            failed_routes: Default::default(),
            capacity_seen: Default::default(),
            charges: Default::default(),
            hub: Default::default(),
            ledgers: Default::default(),
            fenced_noted: Default::default(),
            #[cfg(feature = "cables-mcp")]
            secret_runs: Default::default(),
        };
        let result = create_mission(
            State(state.clone()),
            Json(CreateMission {
                mission_id: MissionId::try_new("mission-1").unwrap(),
                operation_id: Some("guatiao".to_owned()),
                prompt: "inspect the service".to_owned(),
                agent_id: Some("JamesBond".to_owned()),
                role: None,
                tags: Vec::new(),
            }),
        )
        .await;
        let (status, Json(mission)) = match result {
            Ok(value) => value,
            Err(_) => panic!("valid registered Mission was rejected"),
        };
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(mission.operation_id.as_deref(), Some("G"));
        assert_eq!(mission.agent_id.as_deref(), Some("007"));

        let selected = create_mission(
            State(state.clone()),
            Json(CreateMission {
                mission_id: MissionId::try_new("mission-role-tag").unwrap(),
                operation_id: Some("G".to_owned()),
                prompt: "implement the service".to_owned(),
                agent_id: None,
                role: Some("plan/implementation".to_owned()),
                tags: vec!["rust".to_owned()],
            }),
        )
        .await;
        let (_, Json(selected)) = require(selected, "role/tag assignment should resolve");
        assert_eq!(selected.agent_id.as_deref(), Some("008"));
        assert_eq!(selected.role_id.as_deref(), Some("plan"));
        let Json(roles) = list_agent_roles(State(state.clone())).await;
        assert_eq!(roles.len(), 1);
        assert_eq!(roles[0].id, "plan");

        let rejected = create_mission(
            State(state),
            Json(CreateMission {
                mission_id: MissionId::try_new("mission-3").unwrap(),
                operation_id: Some("missing".to_owned()),
                prompt: "inspect the service".to_owned(),
                agent_id: Some("JamesBond".to_owned()),
                role: None,
                tags: Vec::new(),
            }),
        )
        .await;
        assert!(rejected.is_err());
    }
}
