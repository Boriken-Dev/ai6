//! Cables between Missions and people: the endpoints, who may reach whom, and their audit.

use super::*;

/// Writes the audit record of a Cable an assistant is about to send for a person, before the
/// relay stores it (its person audit log); `Err` makes the relay refuse the send.
pub(super) fn write_cable_audit(
    registry: &dyn RegistryBackend,
    station: &str,
    record: &crate::directorates::registry::cables::CableAuditRecord,
) -> Result<(), String> {
    match crossing_cable_audit(record).or_else(|| person_cable_audit(station, record)) {
        Some(audit) => registry
            .record_audit(&audit)
            .map_err(|error| error.to_string()),
        None => Err("not a Cable the log keeps".to_owned()),
    }
}

/// Records a send for a person the relay refused, best effort (its audit sink); accepted ones
/// are written before they are stored, by [`write_person_cable_audit`].
pub(super) fn audit_refused_cable_for_person(
    registry: &dyn RegistryBackend,
    station: &str,
    record: &crate::directorates::registry::cables::CableAuditRecord,
) {
    if record.decision == "accepted" {
        return;
    }
    if let Some(audit) = person_cable_audit(station, record)
        && let Err(error) = registry.record_audit(&audit)
    {
        tracing::error!(%error, "the audit record of a Cable refused for a person was not written");
    }
}

/// The audit log entry of a Cable an assistant sent, or was refused, on a person's behalf:
/// action `cable.send`, the person as actor, `<agent> <decision> <target> <cable id>` as
/// target. Other relay records are metadata the relay keeps to itself.
/// The audit log entry of a Cable that crosses an Operation: `cable.send` or, on the reading
/// side, `cable.read`; `<scope>:<name> <cable id>` as target.
fn crossing_cable_audit(
    record: &crate::directorates::registry::cables::CableAuditRecord,
) -> Option<crate::directorates::registry::store::AuditRecord> {
    let crossing = record.crossing.as_ref()?;
    let reading = record.event == "cable_read";
    let resource = match (&crossing.compartment, reading) {
        (Some(compartment), false) => format!("compartment:{compartment}"),
        _ => format!("operation:{}", crossing.operation),
    };
    let scope = format!("{:?}", record.target_scope).to_lowercase();
    let mut target = match &record.target_name {
        Some(name) => format!("{scope}:{name}"),
        None => scope,
    };
    target.push(' ');
    target.push_str(record.cable_id.as_deref().unwrap_or("-"));
    let mut end = target.len().min(500);
    while !target.is_char_boundary(end) {
        end -= 1;
    }
    target.truncate(end);
    Some(crate::directorates::registry::store::AuditRecord {
        id: format!("cable.crossing-{}", uuid::Uuid::new_v4().simple()),
        actor: record
            .on_behalf_of
            .clone()
            .unwrap_or_else(|| format!("agent:{}", record.agent)),
        action: if reading { "cable.read" } else { "cable.send" }.to_owned(),
        operation: record.operation.clone(),
        resource: Some(resource),
        target,
        at: record.at,
    })
}

fn person_cable_audit(
    station: &str,
    record: &crate::directorates::registry::cables::CableAuditRecord,
) -> Option<crate::directorates::registry::store::AuditRecord> {
    let person = record.on_behalf_of.as_ref()?;
    if !matches!(record.event, "cable_send" | "cable_retry") {
        return None;
    }
    let target = match &record.target_name {
        Some(name) => format!("{:?}:{name}", record.target_scope).to_lowercase(),
        None => format!("{:?}", record.target_scope).to_lowercase(),
    };
    let mut target = format!(
        "{} {} {target} {}",
        record.agent,
        record.decision,
        record.cable_id.as_deref().unwrap_or("-")
    );
    let mut end = target.len().min(500);
    while !target.is_char_boundary(end) {
        end -= 1;
    }
    target.truncate(end);
    Some(crate::directorates::registry::store::AuditRecord {
        id: format!("cable.send-{}", uuid::Uuid::new_v4().simple()),
        actor: person.clone(),
        action: "cable.send".to_owned(),
        operation: record.operation.clone(),
        resource: Some(format!("station:{station}")),
        target,
        at: record.at,
    })
}

pub(super) fn cable_endpoints(
    roster: &Roster,
    missions: &Mutex<MissionStore>,
    runs: &Mutex<BTreeMap<String, AgentOperation>>,
    station_id: &str,
) -> Vec<CableEndpoint> {
    let Ok(missions) = missions.lock() else {
        return Vec::new();
    };
    let Ok(runs) = runs.lock() else {
        return Vec::new();
    };
    let active: Vec<_> = missions
        .list()
        .into_iter()
        .filter_map(|mission| {
            // A Run waiting at a prompt is between turns, not gone: a Cable reaches it.
            let between_turns =
                mission.state == MissionState::Blocked && mission.blocked_reason.is_none();
            if mission.state != MissionState::Working && !between_turns {
                return None;
            }
            let (operation, agent) = (mission.operation_id.as_ref()?, mission.agent_id.as_ref()?);
            let run_id = runs
                .get(mission.mission_id.as_str())?
                .run_id
                .as_ref()?
                .to_string();
            Some((
                operation.clone(),
                agent.clone(),
                mission.mission_id.to_string(),
                run_id,
            ))
        })
        .collect();

    let mut endpoints = Vec::new();
    for operation in roster.operations() {
        let Ok(agents) = roster.agents_for_operation(&operation.id) else {
            continue;
        };
        for agent in agents {
            let active_runs: Vec<_> = active
                .iter()
                .filter(|(operation_id, agent_id, _, _)| {
                    operation_id == &operation.id && agent_id == &agent.id
                })
                .collect();
            for (_, _, mission_id, run_id) in active_runs {
                if let Ok(endpoint) = CableEndpoint::try_new(
                    agent.id.clone(),
                    operation.id.clone(),
                    operation.theater.clone(),
                    station_id.to_owned(),
                    Some(run_id.clone()),
                    Some(mission_id.clone()),
                ) {
                    endpoints.push(endpoint);
                }
            }
        }
    }
    endpoints
}

/// Where a Cable waits when its addressee has no live Run: the Agent `target` names in each
/// Operation it serves, or for the Operation it names (its coordinating role) the Agent of its
/// charge or, with no charge, its 00 Agents.
pub(super) fn cable_residents(
    roster: &Roster,
    station: &str,
    target: &CableTarget,
) -> Vec<CableEndpoint> {
    let now = unix_now() as i64;
    let mut found = Vec::new();
    let mut serve = |operation: &roster::Operation, agent: &roster::Agent| -> bool {
        if agent.retirement(now) == roster::Retirement::Retired {
            return false;
        }
        match CableEndpoint::try_new(
            agent.id.clone(),
            operation.id.clone(),
            operation.theater.clone(),
            station.to_owned(),
            None,
            None,
        ) {
            Ok(endpoint) => {
                found.push(endpoint);
                true
            }
            Err(_) => false,
        }
    };
    match (target.scope(), target.name()) {
        (CableScope::Agent, Some(name)) => {
            let mut posted = false;
            for operation in roster.operations() {
                if let Ok(agent) = roster.agent(Some(&operation.id), name) {
                    posted |= serve(operation, &agent);
                }
            }
            // A charge's Agent is kept by the charge, not posted to the Operation its Cables go in,
            // and a charge that has taken no turn has no Run to be reached at: the Cable waits for
            // the charge in that Operation all the same.
            if !posted && let Ok(agent) = roster.agent(None, name) {
                for charge in roster.charges().values() {
                    let kept_by =
                        |id: &str| id == agent.id || agent.aliases.iter().any(|a| a == id);
                    if kept_by(&charge.settings.agent)
                        && let Some(operation) = charge
                            .settings
                            .cable_operation(&charge.scope)
                            .and_then(|operation| roster.operation(operation).ok())
                    {
                        serve(operation, &agent);
                    }
                }
            }
        }
        (CableScope::Operation, Some(name)) => {
            if let Ok(operation) = roster.operation(name) {
                let charge = roster.charges().get(&format!(
                    "{}{}",
                    crate::directorates::m::charges::OPERATION_PREFIX,
                    operation.id
                ));
                if let Some(charge) = charge {
                    if let Ok(agent) = roster
                        .agent(Some(&operation.id), &charge.settings.agent)
                        .or_else(|_| roster.agent(None, &charge.settings.agent))
                    {
                        serve(operation, &agent);
                    }
                } else {
                    for agent in roster
                        .agents_for_operation(&operation.id)
                        .unwrap_or_default()
                    {
                        if agent.clearance == "00" {
                            serve(operation, &agent);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    found
}

fn cable_principal(
    state: &DaemonState,
    mission_id: &str,
) -> Result<CablePrincipal, ApiErrorResponse> {
    let mission = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .get(mission_id)
        .cloned()
        .ok_or_else(|| mission_error(MissionError::NotFound))?;
    if mission.state != MissionState::Working {
        return Err(conflict("Cable access requires a working Mission"));
    }
    let operation_id = mission
        .operation_id
        .as_deref()
        .ok_or_else(|| configuration_error("Cable access requires an Operation"))?;
    let agent_id = mission
        .agent_id
        .as_deref()
        .ok_or_else(|| configuration_error("Cable access requires an assigned Agent"))?;
    let run_id = state
        .runs
        .lock()
        .map_err(|_| internal_error())?
        .get(mission_id)
        .and_then(|operation| operation.run_id.as_ref())
        .ok_or_else(|| conflict("Cable access requires a managed Agent Run"))?
        .to_string();
    let operation = state
        .roster
        .operation(operation_id)
        .map_err(configuration_error)?;
    CablePrincipal::try_new(
        agent_id.to_owned(),
        operation.id.clone(),
        operation.theater.clone(),
        state.station_id.clone(),
        Some(run_id),
        Some(mission_id.to_owned()),
    )
    .map_err(|_| configuration_error("Mission has invalid Cable identity"))
}

pub(super) async fn discover_cables(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
) -> Result<Json<Vec<CablePeer>>, ApiErrorResponse> {
    let principal = cable_principal(&state, &mission_id)?;
    let peers = state
        .cables
        .discover(&principal)
        .map_err(cable_error)?
        .into_iter()
        .map(|endpoint| CablePeer {
            agent: endpoint.agent().to_owned(),
            operation: endpoint.operation().to_owned(),
            theater: endpoint.theater().map(str::to_owned),
            station: endpoint.station().to_owned(),
            run_id: endpoint.run_id().map(str::to_owned),
            mission_id: endpoint.mission_id().map(str::to_owned),
        })
        .collect();
    Ok(Json(peers))
}

pub(super) async fn cable_inbox(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
    axum::extract::Query(query): axum::extract::Query<CableInboxQuery>,
) -> Result<Json<Vec<CableDelivery>>, ApiErrorResponse> {
    let principal = cable_principal(&state, &mission_id)?;
    let limit = query.limit.unwrap_or(100);
    if !(1..=1_000).contains(&limit) {
        return Err(bad_request("Cable inbox limit must be between 1 and 1000"));
    }
    state
        .cables
        .inbox(&principal, limit)
        .map(Json)
        .map_err(cable_error)
}

pub(super) async fn held_cables(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
    axum::extract::Query(query): axum::extract::Query<CableInboxQuery>,
) -> Result<Json<Vec<CableHeldDelivery>>, ApiErrorResponse> {
    let principal = cable_principal(&state, &mission_id)?;
    let limit = query.limit.unwrap_or(100);
    if !(1..=1_000).contains(&limit) {
        return Err(bad_request("Held Cable limit must be between 1 and 1000"));
    }
    state
        .cables
        .held(&principal, limit)
        .map(Json)
        .map_err(cable_error)
}

pub(super) async fn release_cable(
    State(state): State<DaemonState>,
    axum::extract::Path((mission_id, cable_id)): axum::extract::Path<(String, String)>,
) -> Result<Json<CableRelease>, ApiErrorResponse> {
    let principal = cable_principal(&state, &mission_id)?;
    state
        .cables
        .release(&principal, &cable_id)
        .map(Json)
        .map_err(cable_error)
}

pub(super) async fn send_cable(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
    Json(request): Json<SendCable>,
) -> Result<(StatusCode, Json<CableReceipt>), ApiErrorResponse> {
    let principal = cable_principal(&state, &mission_id)?;
    let mut send = CableSendRequest::new(request.target, request.body, request.idempotency_key);
    if let Some(ttl) = request.ttl_seconds {
        send = send.ttl(ttl);
    }
    if let Some(conversation_id) = request.conversation_id {
        send = send.conversation(conversation_id);
    }
    let cable = state.cables.send(&principal, send).map_err(cable_error)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(CableReceipt::from_id(
            cable.id(),
            cable.created_at(),
            cable.expires_at(),
        )),
    ))
}

pub(super) async fn acknowledge_cable(
    State(state): State<DaemonState>,
    axum::extract::Path((mission_id, cable_id)): axum::extract::Path<(String, String)>,
) -> Result<StatusCode, ApiErrorResponse> {
    let principal = cable_principal(&state, &mission_id)?;
    state
        .cables
        .acknowledge(&principal, &cable_id)
        .map_err(cable_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn reply_cable(
    State(state): State<DaemonState>,
    axum::extract::Path((mission_id, cable_id)): axum::extract::Path<(String, String)>,
    Json(request): Json<ReplyCable>,
) -> Result<(StatusCode, Json<CableReceipt>), ApiErrorResponse> {
    let principal = cable_principal(&state, &mission_id)?;
    let cable = state
        .cables
        .reply(&principal, &cable_id, request.body, request.idempotency_key)
        .map_err(cable_error)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(CableReceipt::from_id(
            cable.id(),
            cable.created_at(),
            cable.expires_at(),
        )),
    ))
}

fn cable_error(error: CableRelayError) -> ApiErrorResponse {
    match error {
        CableRelayError::Unavailable => forbidden("Cable target is unavailable or not authorized"),
        CableRelayError::InvalidRequest => bad_request("Cable request is invalid"),
        CableRelayError::RegistryUnavailable => unavailable("Cable relay is unavailable"),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SendCable {
    target: CableTarget,
    body: String,
    idempotency_key: String,
    ttl_seconds: Option<f64>,
    conversation_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplyCable {
    body: String,
    idempotency_key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CableInboxQuery {
    limit: Option<usize>,
}

#[derive(Debug, Serialize)]
pub(super) struct CablePeer {
    agent: String,
    operation: String,
    theater: Option<String>,
    station: String,
    run_id: Option<String>,
    mission_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct CableReceipt {
    cable_id: String,
    created_at: f64,
    expires_at: f64,
}

impl CableReceipt {
    fn from_id(cable_id: &str, created_at: f64, expires_at: f64) -> Self {
        Self {
            cable_id: cable_id.to_owned(),
            created_at,
            expires_at,
        }
    }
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
    async fn cable_send_binds_identity_to_the_active_mission_and_delivers_to_authorized_peer() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("operations.toml"),
            "[operation.G]\nclearance = \"00\"\nroster = [\"007\", \"008\"]\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("agents.toml"),
            "[agent.007]\nhandler = \"mock-agent\"\nclearance = \"00\"\n[agent.008]\nhandler = \"mock-agent\"\nclearance = \"00\"\n",
        )
        .unwrap();

        let run_id = RunId::try_new("run-007").unwrap();
        let mission_id = MissionId::try_new("mission-007").unwrap();
        let receiver_run_id = RunId::try_new("run-008").unwrap();
        let receiver_mission_id = MissionId::try_new("mission-008").unwrap();
        let mut missions = MissionStore::default();
        missions
            .create(
                mission_id.clone(),
                Some("G".to_owned()),
                "review the change".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        missions
            .transition(mission_id.as_str(), MissionState::Working)
            .unwrap();
        missions
            .attach_run(mission_id.as_str(), run_id.clone())
            .unwrap();
        missions
            .create(
                receiver_mission_id.clone(),
                Some("G".to_owned()),
                "review the change".to_owned(),
                Some("008".to_owned()),
                None,
            )
            .unwrap();
        missions
            .transition(receiver_mission_id.as_str(), MissionState::Working)
            .unwrap();
        missions
            .attach_run(receiver_mission_id.as_str(), receiver_run_id.clone())
            .unwrap();

        let roster = Arc::new(Roster::read_dir(dir.path()).unwrap());
        let missions = Arc::new(Mutex::new(missions));
        let mut operations = BTreeMap::new();
        for (mission, run) in [
            (mission_id.as_str(), run_id.clone()),
            (receiver_mission_id.as_str(), receiver_run_id.clone()),
        ] {
            operations.insert(
                mission.to_owned(),
                AgentOperation {
                    handler_provider: "mock-agent".to_owned(),
                    terminal_provider: "mock-terminal".to_owned(),
                    working_directory: dir.path().to_string_lossy().into_owned(),
                    environment: BTreeMap::new(),
                    model: None,
                    effort: None,
                    cover: None,
                    safe_house: None,
                    run: Arc::new(Mutex::new(
                        MockRun::new(run.clone(), "working").into_object(),
                    )),
                    watchdog: Watchdog::default(),
                    exposure: ExposureGate::default(),
                    gate: RunGate::default(),
                    run_id: Some(run),
                    clearance: "field".to_owned(),
                    resumed: false,
                    cache: None,
                    runner: None,
                    reach: ReachWatch::default(),
                    _web_proxy: None,
                    #[cfg(feature = "cables-mcp")]
                    cables_mcp: None,
                    #[cfg(feature = "cables-mcp")]
                    _theater_mcp: None,
                    #[cfg(feature = "publisher")]
                    telemetry: None,
                },
            );
        }
        let runs = Arc::new(Mutex::new(operations));

        let registry = Arc::new(FileRegistry::open(dir.path().join("registry")));
        let station_target =
            CableTarget::try_new(CableScope::Station, Some("local".to_owned())).unwrap();
        let endpoint_roster = roster.clone();
        let endpoint_missions = missions.clone();
        let endpoint_runs = runs.clone();
        let relay = CableRelay::new(
            registry,
            CablePolicy::try_new(
                vec![
                    CableGrant::try_new(
                        "007".to_owned(),
                        CableAction::Send,
                        station_target.clone(),
                    )
                    .unwrap(),
                    CableGrant::try_new("008".to_owned(), CableAction::Receive, station_target)
                        .unwrap(),
                    CableGrant::try_new(
                        "007".to_owned(),
                        crate::directorates::registry::cables::CableAction::Release,
                        CableTarget::try_new(CableScope::Station, Some("local".to_owned()))
                            .unwrap(),
                    )
                    .unwrap(),
                ],
                BTreeMap::from([(
                    "008".to_owned(),
                    crate::directorates::registry::cables::CableInboundMode::Hold,
                )]),
            )
            .unwrap(),
            move || {
                cable_endpoints(
                    &endpoint_roster,
                    &endpoint_missions,
                    &endpoint_runs,
                    "local",
                )
            },
            BTreeMap::new(),
        );
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(plugins::Plugins::scan(&[])),
            roster,
            intake: Arc::new(FileRegistry::open(dir.path().join("registry"))),
            missions,
            runs,
            cables: Arc::new(relay),
            station_id: "local".to_owned(),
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

        let response = send_cable(
            State(state.clone()),
            axum::extract::Path(mission_id.to_string()),
            Json(SendCable {
                target: CableTarget::try_new(CableScope::Station, Some("local".to_owned()))
                    .unwrap(),
                body: "Please review the API change".to_owned(),
                idempotency_key: "mission-007-request-1".to_owned(),
                ttl_seconds: None,
                conversation_id: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(response.0, StatusCode::ACCEPTED);
        let cable_id = response.1.cable_id.clone();

        let Json(held) = held_cables(
            State(state.clone()),
            axum::extract::Path(mission_id.to_string()),
            axum::extract::Query(CableInboxQuery { limit: None }),
        )
        .await
        .unwrap();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].cable_id, cable_id);
        let Json(released) = release_cable(
            State(state.clone()),
            axum::extract::Path((mission_id.to_string(), cable_id)),
        )
        .await
        .unwrap();
        assert_eq!(released.delivered, 1);

        let receiver = crate::directorates::registry::cables::CablePrincipal::try_new(
            "008".to_owned(),
            "G".to_owned(),
            None,
            "local".to_owned(),
            Some("run-008".to_owned()),
            Some("mission-008".to_owned()),
        )
        .unwrap();
        let deliveries = state.cables.inbox(&receiver, 10).unwrap();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].from_agent, "007");
        assert_eq!(deliveries[0].run_id.as_deref(), Some("run-007"));
        assert_eq!(deliveries[0].mission_id.as_deref(), Some("mission-007"));
        assert_eq!(deliveries[0].body, "Please review the API change");
        assert!(
            serde_json::from_value::<SendCable>(serde_json::json!({
                "target": {"scope":"station", "name":"G"},
                "body": "spoof",
                "idempotency_key": "spoof-1",
                "sender_agent": "008"
            }))
            .is_err()
        );
    }
}
