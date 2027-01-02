//! The Mission endpoints' request types and the steps they share: create, read, transition, attach, the working area.

use super::*;

pub(super) struct AgentOperation {
    pub(super) handler_provider: String,
    pub(super) terminal_provider: String,
    pub(super) working_directory: String,
    pub(super) environment: BTreeMap<String, String>,
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) cover: Option<CoverAudit>,
    pub(super) safe_house: Option<SafeHouse>,
    pub(super) run: Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    pub(super) watchdog: Watchdog,
    pub(super) exposure: ExposureGate,
    pub(super) gate: RunGate,
    pub(super) run_id: Option<RunId>,
    /// The clearance the harness was launched at, which fixed its tools. One taken up from a
    /// runner holds what its launch gave it, or `00` when no record says.
    pub(super) clearance: String,
    /// Whether `run_id` is the Run this harness was asked to resume, which what its stream
    /// reports must match.
    pub(super) resumed: bool,
    /// The prompt cache lifetime the Run was launched asking for, which the usage ledger notes.
    pub(super) cache: Option<crate::directorates::medical::usage::CacheAsk>,
    /// Set when a runner on the Theater supervises the harness.
    pub(super) runner: Option<RunnerAttachment>,
    /// Whether a harness on another host can still be reached, and why it was lost if not.
    pub(super) reach: ReachWatch,
    /// The proxy this Run's web tools go through, for as long as the Run lives.
    pub(super) _web_proxy: Option<egress::RunProxy>,
    #[cfg(feature = "cables-mcp")]
    pub(super) cables_mcp: Option<cables_mcp::Endpoint>,
    #[cfg(feature = "cables-mcp")]
    pub(super) _theater_mcp: Option<theater_mcp::Hands>,
    #[cfg(feature = "publisher")]
    pub(super) telemetry: Option<Arc<RunTelemetry>>,
}

/// Coordinates operator requests with a Run's event pump.
///
/// The pump holds the Run lock for up to a second per poll and takes it again at once,
/// and `std::sync::Mutex` is not fair: without a turn, an operator message can wait for as
/// long as the Run stays quiet.
#[derive(Clone, Default)]
pub(super) struct RunGate {
    waiting: Arc<AtomicUsize>,
    closing: Arc<AtomicBool>,
}

impl RunGate {
    /// Takes the Run lock for an operator request, ahead of the pump's next poll.
    pub(super) fn lock<'a, T: ?Sized>(&self, run: &'a Mutex<T>) -> LockResult<MutexGuard<'a, T>> {
        self.waiting.fetch_add(1, Ordering::AcqRel);
        let guard = run.lock();
        self.waiting.fetch_sub(1, Ordering::AcqRel);
        guard
    }

    /// Waits until no operator request is queued for the Run lock.
    pub(super) fn yield_to_operator(&self) {
        while self.waiting.load(Ordering::Acquire) > 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Marks the Run as ending, before its Mission's final transition.
    pub(super) fn close(&self) {
        self.closing.store(true, Ordering::Release);
    }

    pub(super) fn is_closing(&self) -> bool {
        self.closing.load(Ordering::Acquire)
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct CreateMission {
    pub(super) mission_id: MissionId,
    pub(super) operation_id: Option<String>,
    pub(super) prompt: String,
    pub(super) agent_id: Option<String>,
    pub(super) role: Option<String>,
    #[serde(default)]
    pub(super) tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TransitionMission {
    pub(super) state: MissionState,
}

#[derive(Debug, Deserialize)]
pub(super) struct AttachRun {
    run_id: RunId,
}

#[derive(Debug, Deserialize)]
pub(super) struct StartMission {
    pub(super) working_directory: Option<String>,
    #[serde(default)]
    pub(super) initial_context: Vec<String>,
    #[serde(default)]
    pub(super) environment: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct SendMessage {
    pub(super) text: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct ResumeMission {
    pub(super) message: Option<String>,
    #[serde(default)]
    pub(super) environment: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
pub(super) struct MissionEvent {
    pub(super) mission: Mission,
    pub(super) event: Option<AgentEvent>,
}

#[derive(Debug, Deserialize)]
pub(super) struct EventQuery {
    pub(super) timeout_ms: Option<i64>,
}

#[derive(Debug, Serialize)]
pub(super) struct ApiError {
    pub(super) error: String,
}

pub(super) async fn list_missions(
    State(state): State<DaemonState>,
) -> Result<Json<Vec<Mission>>, ApiErrorResponse> {
    let missions = state.missions.lock().map_err(|_| internal_error())?;
    Ok(Json(missions.list()))
}

pub(super) async fn get_mission(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
) -> Result<Json<Mission>, ApiErrorResponse> {
    let missions = state.missions.lock().map_err(|_| internal_error())?;
    missions
        .get(&mission_id)
        .cloned()
        .map(Json)
        .ok_or_else(|| mission_error(MissionError::NotFound))
}

pub(super) async fn create_mission(
    State(mut state): State<DaemonState>,
    Json(request): Json<CreateMission>,
) -> Result<(StatusCode, Json<Mission>), ApiErrorResponse> {
    // An Operation set a second ago may not be in this roster yet: it is read again before the
    // person is told there is none.
    if request
        .operation_id
        .as_deref()
        .is_some_and(|key| state.roster.operation(key).is_err())
    {
        let (reading, since) = (state.clone(), std::time::Instant::now());
        if let Ok(Ok(fresh)) = tokio::task::spawn_blocking(move || reading.read_again(since)).await
        {
            state = fresh;
        }
    }
    let operation_id = request
        .operation_id
        .as_deref()
        .map(|key| {
            state
                .roster
                .operation(key)
                .map(|operation| operation.id.clone())
        })
        .transpose()
        .map_err(configuration_error)?;
    let role_id = request
        .role
        .as_deref()
        .map(|key| configured_agent_role(&state, operation_id.as_deref(), key).map(|role| role.id))
        .transpose()
        .map_err(configuration_error)?;
    let agent = if let Some(key) = request.agent_id.as_deref() {
        let agent = state
            .roster
            .agent(operation_id.as_deref(), key)
            .map_err(configuration_error)?;
        if let Some(retired) = agents::retired(&state, &agent) {
            return Err(configuration_error(retired));
        }
        Some(agent)
    } else if request.role.is_some() || !request.tags.is_empty() {
        Some(
            agents::select(
                &state,
                operation_id.as_deref(),
                request.role.as_deref(),
                &request.tags,
                Some(&available_handlers(&state)),
                &[],
            )
            .map_err(configuration_error)?,
        )
    } else {
        None
    };
    if let (Some(agent), Some(role)) = (&agent, &role_id)
        && !agent.has_role(role)
    {
        return Err(configuration_error(format!(
            "Agent {:?} does not have role {role:?}",
            agent.id
        )));
    }
    let mut missions = state.missions.lock().map_err(|_| internal_error())?;
    let mission = missions
        .create(
            request.mission_id,
            operation_id,
            request.prompt,
            agent.map(|agent| agent.id),
            role_id,
        )
        .map_err(mission_error)?;
    Ok((StatusCode::CREATED, Json(mission)))
}

pub(super) struct WorkingArea {
    pub(super) path: String,
    pub(super) safe_house: Option<SafeHouse>,
}

/// Why a Mission has no working area, and whether trying again would find the same: a safe
/// house that is missing or corrupt, or an Operation with no checkout, does not mend itself.
#[derive(Debug)]
pub(super) struct AreaError {
    reason: String,
    permanent: bool,
}

impl AreaError {
    fn permanent(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            permanent: true,
        }
    }

    /// The same reason as `told` words it.
    pub(super) fn told(mut self, told: impl FnOnce(&str) -> String) -> Self {
        self.reason = told(&self.reason);
        self
    }
}

impl From<String> for AreaError {
    fn from(reason: String) -> Self {
        Self {
            reason,
            permanent: false,
        }
    }
}

impl From<AreaError> for ApiErrorResponse {
    fn from(error: AreaError) -> Self {
        if error.permanent {
            unstartable(error.reason)
        } else {
            configuration_error(error.reason)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_working_area(
    roster: &Roster,
    plugins: &plugins::Plugins,
    operation_id: Option<&str>,
    requested: Option<&str>,
    state_root: Option<&Path>,
    mission: &Mission,
    checkpoint: Option<SafeHouseCheckpoint>,
    roll_over: bool,
) -> Result<WorkingArea, AreaError> {
    let requested = requested.filter(|path| !path.trim().is_empty());
    let Some(operation_id) = operation_id else {
        let path = requested.ok_or_else(|| {
            "Mission needs a working_directory when it has no registered Operation".to_owned()
        })?;
        let path = Path::new(path);
        if !path.is_absolute() || !path.is_dir() {
            return Err("working_directory must be an existing absolute directory"
                .to_owned()
                .into());
        }
        return Ok(WorkingArea {
            path: path.to_string_lossy().into_owned(),
            safe_house: None,
        });
    };
    let operation = roster
        .operation(operation_id)
        .map_err(|error| error.to_string())?;
    let checkout = operation.path.as_ref().ok_or_else(|| {
        AreaError::permanent(format!(
            "Operation {:?} has no local checkout path",
            operation.id
        ))
    })?;
    if !checkout.is_dir() {
        return Err(format!(
            "Operation {:?} checkout {} is not an existing directory",
            operation.id,
            checkout.display()
        )
        .into());
    }
    let has_provider = operation.safe_house_provider().is_some();
    let isolate = has_provider && operation.workspace.isolate;
    if isolate && requested.is_some() {
        return Err(format!(
            "Operation {:?} workdirs are allocated by AI6 safe-house policy",
            operation.id
        )
        .into());
    }
    let in_place = match requested {
        Some(path) => {
            let requested = Path::new(path);
            if !requested.is_absolute() || !requested.is_dir() || !requested.starts_with(checkout) {
                return Err(format!(
                    "working_directory must be an existing absolute directory inside Operation {:?}",
                    operation.id
                )
                .into());
            }
            path.to_owned()
        }
        None => checkout.to_string_lossy().into_owned(),
    };
    let name = mission
        .handle
        .as_deref()
        .unwrap_or(mission.mission_id.as_str());
    // A later run continues in the safe house the earlier one left.
    let kept = mission.safe_house.clone().filter(|report| report.kept);
    let open = |reopen| {
        open_safe_house(
            plugins,
            operation,
            name,
            &mission.prompt,
            state_root,
            isolate,
            reopen,
            checkpoint.clone(),
        )
    };
    let safe_house = match open(kept.clone()) {
        // A standing Mission is not stuck behind a safe house that cannot be resumed: its next
        // window starts in a fresh one.
        Err(error) if roll_over && kept.is_some() => {
            tracing::warn!(%error, "Mission {name:?} could not resume its safe house, so it starts a fresh one");
            let there = kept.as_ref().is_some_and(|old| Path::new(&old.path).exists());
            open(None).map(|opened| {
                opened.map(|house| match &kept {
                    Some(old) => house.rolled_over(old, &error, there),
                    None => house,
                })
            })
        }
        opened => opened,
    }
    .map_err(AreaError::permanent)?;
    let path = match safe_house.as_ref().filter(|house| house.is_isolated()) {
        Some(house) => house.path().to_string_lossy().into_owned(),
        None => in_place,
    };
    Ok(WorkingArea { path, safe_house })
}

/// Says what counts as a started Run's first sign of life: a JSON harness speaks in parsed events
/// (raw bytes are not its first request); a harness a wrapper launches speaks after the wrapper's
/// marker, so a spawn banner is not the harness.
pub(super) fn gate_start(watchdog: &Watchdog, wrapped: bool, json: bool) {
    if wrapped {
        watchdog.start_after_marker();
    }
    if json {
        watchdog.start_on_events();
    }
}

/// Opens an Operation's safe house through its provider; `None` when it has no provider.
/// `name`, the Mission's handle when it opens, names its branch and directory. `reopen`
/// re-attaches to a safe house an earlier run left behind on this Station; `checkpoint` starts
/// from the work a lost run saved elsewhere.
#[allow(clippy::too_many_arguments)]
pub(super) fn open_safe_house(
    plugins: &plugins::Plugins,
    operation: &roster::Operation,
    name: &str,
    title: &str,
    state_root: Option<&Path>,
    isolate: bool,
    reopen: Option<SafeHouseReport>,
    checkpoint: Option<SafeHouseCheckpoint>,
) -> Result<Option<SafeHouse>, String> {
    let Some(provider_id) = operation.safe_house_provider() else {
        return Ok(None);
    };
    let source = operation
        .workspace
        .source
        .as_ref()
        .or(operation.path.as_ref())
        .ok_or_else(|| format!("Operation {:?} has no local checkout path", operation.id))?;
    let root = match state_root {
        Some(path) => path.to_path_buf(),
        None => crate::bootstrap::platform_state_dir().map_err(|error| error.to_string())?,
    };
    let provider = plugins
        .safehouse(&provider_id, None)
        .map_err(|error| error.to_string())?;
    let build = |provider: &str, settings: &crate::station::sources::SourceSettings| {
        crate::station::sources::build_source(plugins, provider, settings)
    };
    // A checkpoint an older build recorded names its remote, which the source checkout's own
    // configuration resolves: it is read at the address of the Operation's record, or refused.
    let checkpoint = checkpoint
        .filter(|_| reopen.is_none() && isolate)
        .map(|mut checkpoint| {
            checkpoint.remote = crate::station::source_reads::recorded_address(
                operation,
                &checkpoint.remote,
                &build,
            )?;
            Ok::<_, String>(checkpoint)
        })
        .transpose()?;
    let repository = crate::station::source_reads::operation_address(operation, &build)
        .ok()
        .map(|address| address.as_str().to_owned());
    let spec = SafeHouseSpec {
        operation_id: operation.id.clone(),
        mission_id: name.to_owned(),
        title: title.to_owned(),
        source: source.to_string_lossy().into_owned(),
        base: operation.workspace.base.clone(),
        branch: operation.workspace.branch.clone(),
        isolate,
        state_root: root.to_string_lossy().into_owned(),
        // Only a new safe house starts from a checkpoint.
        checkpoint,
        reopen,
        trial: None,
        clone: None,
        repository,
        allow_rewritten_base: operation.workspace.allow_rewritten_base,
    };
    SafeHouse::open(provider.as_ref(), &spec)
        .map(|house| {
            let address = spec.repository.as_deref().unwrap_or_default();
            Some(
                house.stale_base_said(|why| {
                    crate::directorates::m::repository::said_of(address, why)
                }),
            )
        })
        .map_err(|error| {
            let from = spec.checkpoint.as_ref().map_or("", |saved| &saved.remote);
            crate::directorates::m::repository::said_of(from, &error.to_string())
        })
}

pub(super) fn configure_station_cover(
    roster: &Roster,
    operation_id: Option<&str>,
    agent_id: &str,
    model: &str,
    environment: &mut BTreeMap<String, String>,
) -> Result<Option<String>, String> {
    let Some(operation_id) = operation_id else {
        return Ok(None);
    };
    let operation = roster
        .operation(operation_id)
        .map_err(|error| error.to_string())?;
    let cover = roster
        .cover(&operation.cover)
        .map_err(|error| error.to_string())?;
    environment.insert("AI6_COVER".to_owned(), cover.name().to_owned());
    if let Some(identity) = &operation.cover_identity {
        environment.insert("GIT_AUTHOR_NAME".to_owned(), identity.name.clone());
        environment.insert("GIT_AUTHOR_EMAIL".to_owned(), identity.email.clone());
        environment.insert("GIT_COMMITTER_NAME".to_owned(), identity.name.clone());
        environment.insert("GIT_COMMITTER_EMAIL".to_owned(), identity.email.clone());
    }
    Ok(Some(cover.briefing(
        operation.cover_identity.as_ref(),
        agent_id,
        model,
    )))
}

pub(super) fn station_cover_audit(
    roster: &Roster,
    operation_id: Option<&str>,
    safe_house: Option<&SafeHouse>,
) -> Result<Option<CoverAudit>, String> {
    let Some(operation_id) = operation_id else {
        return Ok(None);
    };
    let operation = roster
        .operation(operation_id)
        .map_err(|error| error.to_string())?;
    let Some(safe_house) = safe_house else {
        return Ok(None);
    };
    let base = safe_house.base().unwrap_or_default().to_owned();
    let cover = roster
        .cover(&operation.cover)
        .map_err(|error| error.to_string())?;
    Ok(Some(CoverAudit {
        policy: cover.name().to_owned(),
        base,
        identity: operation.cover_identity.clone(),
        fail_on_blow: operation.on_blown == "fail",
    }))
}

pub(super) async fn transition_mission(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
    Json(request): Json<TransitionMission>,
) -> Result<Json<Mission>, ApiErrorResponse> {
    let (mission, was_final) = {
        let mut missions = state.missions.lock().map_err(|_| internal_error())?;
        let was_final = missions
            .get(&mission_id)
            .is_some_and(|mission| is_terminal_state(mission.state));
        let mission = missions
            .transition(&mission_id, request.state)
            .map_err(mission_error)?;
        (mission, was_final)
    };
    sync_run_record(&state, &mission_id);
    publish_lifecycle(&state, &mission_id, mission.state);
    if matches!(
        mission.state,
        MissionState::Done | MissionState::Failed | MissionState::Blown | MissionState::Abandoned
    ) {
        finalize_mission_resources(&state, &mission_id, true, was_final).await?;
    }
    let mission = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .get(&mission_id)
        .cloned()
        .ok_or_else(|| mission_error(MissionError::NotFound))?;
    Ok(Json(mission))
}

pub(super) async fn attach_run(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
    Json(request): Json<AttachRun>,
) -> Result<Json<Mission>, ApiErrorResponse> {
    let mut missions = state.missions.lock().map_err(|_| internal_error())?;
    missions
        .attach_run(&mission_id, request.run_id)
        .map(Json)
        .map_err(mission_error)
}

/// The hold is shared by every Station that can take this Mission's next attempt.
pub(super) fn decision_pause(
    state: &DaemonState,
    operation: Option<&str>,
    mission_id: &str,
) -> Option<String> {
    let operation = state.roster.operation(operation?).ok()?;
    if !operation.green_ink.pause_lane() {
        return None;
    }
    crate::directorates::registry::approvals::decision_pause(
        state.intake.as_ref(),
        &operation.id,
        mission_id,
        state.clock.now() as f64,
    )
    .unwrap_or_else(|error| Some(format!("green ink decisions could not be checked: {error}")))
}

pub(super) fn check_decision_pause(
    state: &DaemonState,
    mission: &Mission,
) -> Result<(), ApiErrorResponse> {
    match decision_pause(
        state,
        mission.operation_id.as_deref(),
        mission.mission_id.as_str(),
    ) {
        Some(error) => Err(ApiErrorResponse(
            StatusCode::LOCKED,
            Json(ApiError { error }),
        )),
        None => Ok(()),
    }
}

/// The Agent as it works in the Mission's Operation now. A roster is read at a poll: an Operation
/// the Registry took a second ago may not be in this one, so when it lacks a name the
/// configuration is read again (`state` becomes the one read), and the Mission is refused only for
/// what the source holds now; when that cannot be read, it waits with the reason (a conflict).
pub(super) async fn agent_after_reading(
    state: &mut DaemonState,
    mission: &Mission,
    agent_id: &str,
    refuse: fn(String) -> ApiErrorResponse,
) -> Result<roster::Agent, ApiErrorResponse> {
    let error = match agents::effective(state, mission.operation_id.as_deref(), agent_id) {
        Ok(agent) => return Ok(agent),
        Err(error) => error.to_string(),
    };
    if !roster::lacks_a_name(&error) {
        return Err(refuse(error));
    }
    let (reading, since) = (state.clone(), std::time::Instant::now());
    let again = tokio::task::spawn_blocking(move || reading.read_again(since))
        .await
        .map_err(|error| runtime_error(format!("configuration read failed: {error}")))?;
    match again {
        Ok(fresh) => {
            *state = fresh;
            agents::effective(state, mission.operation_id.as_deref(), agent_id)
                .map_err(|error| refuse(error.to_string()))
        }
        Err(why) => {
            let reason = format!("{error} ({why})");
            agents::note_waiting(state, mission, Some(reason.clone()));
            Err(conflict(&reason))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;

    use super::super::*;

    use crate::directorates::q::secret_kind::testing::revoked_for;

    use crate::directorates::registry::store::FileRegistry;

    use crate::guatiao::library::ProviderError;

    use std::collections::VecDeque;
    use std::fs;

    use std::sync::Mutex;

    #[tokio::test]
    async fn a_started_run_is_recorded_in_the_shared_registry() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 2, 2);
        start_first_mission(&state).await;

        let hold = run_hold(&state, "mission-1").expect("the Station holds the lease");
        let record = state.intake.run(&hold.id).unwrap().unwrap();
        assert_eq!(record.mission_id, "mission-1");
        assert_eq!(record.station, "test");
        assert_eq!(record.theater.as_deref(), Some(LOCAL_THEATER));
        assert_eq!(record.provider_id.as_deref(), Some("provider-id-007"));
        assert_eq!((record.number, record.predecessor), (1, None));
        assert_eq!(record.fence, hold.fence);

        // Another Station opening the same Registry sees the same record.
        let other = FileRegistry::open(root.path().join("registry"));
        assert_eq!(other.run(&hold.id).unwrap().unwrap().station, "test");

        // Finishing the Mission closes the record.
        let _ = transition_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(TransitionMission {
                state: MissionState::Failed,
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("transition failed: {:?}", error.1.0.error));
        assert_eq!(
            state.intake.run(&hold.id).unwrap().unwrap().status,
            RunStatus::Ended
        );
    }

    #[tokio::test]
    async fn a_backup_policy_posts_the_next_qualified_agent_as_a_new_run() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = limited_state(
            root.path(),
            "on_limit = \"backup\"\n",
            "[agent.007]\nhandler = \"mock-limit\"\npriority = 5\n[agent.008]\nhandler = \"mock-agent\"\n",
            1_000,
        );
        state
            .missions
            .lock()
            .unwrap()
            .transition("mission-2", MissionState::Abandoned)
            .unwrap();
        start_mission_one(&state).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            while state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .map(|mission| (mission.state, mission.agent_id.clone()))
                != Some((MissionState::Queued, Some("008".to_owned())))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the limited Mission is handed to Agent 008");
        let first = run_hold(&state, "mission-1").unwrap();
        // The hand-off queues the Mission before it ends the Run.
        tokio::time::timeout(Duration::from_secs(60), async {
            while state.intake.run(&first.id).unwrap().unwrap().status != RunStatus::Ended {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the limited attempt is closed");

        schedule_queued_once(&state).await;
        wait_for_state(&state, "mission-1", MissionState::Blocked).await;
        let second = run_hold(&state, "mission-1").unwrap();
        assert_eq!((second.number, first.number), (2, 1));
        let record = state.intake.run(&second.id).unwrap().unwrap();
        assert_eq!(record.predecessor.as_deref(), Some(first.id.as_str()));
        assert_eq!(record.status, RunStatus::Active);
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .run_ids
                .len(),
            2,
            "a new Run, not a resume"
        );

        let _ = transition_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(TransitionMission {
                state: MissionState::Failed,
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("transition failed: {:?}", error.1.0.error));
    }

    #[tokio::test]
    async fn scheduler_starts_assigned_missions_within_global_capacity() {
        let scratch = tempfile::Builder::new()
            .prefix("ai6-scheduler-")
            .tempdir()
            .unwrap();
        let dir = scratch.path().to_path_buf();
        fs::create_dir_all(&dir).unwrap();
        let checkout = dir.join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            dir.join("operations.toml"),
            format!(
                "[operation.G]\npath = {:?}\nmax_concurrent = 2\n",
                checkout.to_string_lossy()
            ),
        )
        .unwrap();
        fs::write(
            dir.join("agents.toml"),
            "[agent.007]\nhandler = \"mock-agent\"\nmax_concurrent = 2\n",
        )
        .unwrap();
        let mut missions = MissionStore::default();
        for id in ["mission-1", "mission-2"] {
            missions
                .create(
                    MissionId::try_new(id).unwrap(),
                    Some("G".to_owned()),
                    format!("work for {id}"),
                    Some("007".to_owned()),
                    None,
                )
                .unwrap();
        }
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::read_dir(&dir).unwrap()),
            intake: Arc::new(FileRegistry::open(dir.join("registry"))),
            missions: Arc::new(Mutex::new(missions)),
            runs: Arc::new(Mutex::new(BTreeMap::new())),
            cables: no_op_cables(),
            station_id: "test".to_owned(),
            station: StationConfig::builder().terminal("mock-terminal").build(),
            transports: no_transports(),
            #[cfg(feature = "publisher")]
            publisher: None,
            starting: Arc::new(Mutex::new(BTreeSet::new())),
            max_concurrent_missions: 1,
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
            checkouts: Default::default(),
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

        schedule_queued_once(&state).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let first = state
                    .missions
                    .lock()
                    .unwrap()
                    .get("mission-1")
                    .unwrap()
                    .state;
                if first == MissionState::Blocked {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("scheduler should start the first queued Mission");
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-2")
                .unwrap()
                .state,
            MissionState::Queued
        );
        assert_eq!(state.runs.lock().unwrap().len(), 1);

        let Json(completed) = require(
            transition_mission(
                State(state.clone()),
                axum::extract::Path("mission-1".to_owned()),
                Json(TransitionMission {
                    state: MissionState::Abandoned,
                }),
            )
            .await,
            "first Mission should be abandonable",
        );
        assert_eq!(completed.state, MissionState::Abandoned);
        state.retry_after.lock().unwrap().clear();
        schedule_queued_once(&state).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let second = state
                    .missions
                    .lock()
                    .unwrap()
                    .get("mission-2")
                    .unwrap()
                    .state;
                if second == MissionState::Blocked {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("released capacity should schedule the next Mission");
        assert_eq!(state.runs.lock().unwrap().len(), 1);
        state.stopping.store(true, Ordering::Release);
        let event_pumps = std::mem::take(&mut *state.event_pumps.lock().unwrap());
        for event_pump in event_pumps {
            let _ = event_pump.await;
        }
    }

    #[tokio::test]
    async fn mock_provider_lifecycle_keeps_runtime_responsive_and_reuses_run_id() {
        let scratch = tempfile::Builder::new()
            .prefix("ai6-server-lifecycle-")
            .tempdir()
            .unwrap();
        let dir = scratch.path().to_path_buf();
        fs::create_dir_all(&dir).unwrap();
        let working_directory = dir.join("checkout");
        fs::create_dir_all(&working_directory).unwrap();
        fs::write(
            dir.join("operations.toml"),
            format!(
                "[operation.G]\nname = \"test\"\npath = {:?}\nroster = [\"007\"]\n",
                working_directory.to_string_lossy()
            ),
        )
        .unwrap();
        fs::write(
            dir.join("agents.toml"),
            "[role.case-officer]\npurpose = \"Coordinate a bounded assignment\"\npolicy = \"Follow the brief and ask before restricted actions\"\n[agent.007]\nhandler = \"mock-agent\"\nroles = [\"case-officer\"]\nmodel = \"agent-model\"\neffort = \"low\"\n",
        )
        .unwrap();
        let mission_path = dir.join("missions.json");
        let intake = Arc::new(FileRegistry::open(dir.join("registry")));
        intake
            .put_agent_role(
                "G",
                &AgentRole {
                    require_approval_before_done: false,
                    loadouts: None,
                    deliverables: Vec::new(),
                    id: "case-officer".to_owned(),
                    purpose: "Coordinate this Operation's work".to_owned(),
                    policy: "Use the Operation-specific role policy".to_owned(),
                    review: Default::default(),
                },
            )
            .unwrap();
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::read_dir(&dir).unwrap()),
            intake,
            missions: Arc::new(Mutex::new(MissionStore::open(&mission_path).unwrap())),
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
            checkouts: Default::default(),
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
        let mission_id = MissionId::try_new("mission-lifecycle").unwrap();
        let result = create_mission(
            State(state.clone()),
            Json(CreateMission {
                mission_id: mission_id.clone(),
                operation_id: Some("G".to_owned()),
                prompt: "exercise the daemon".to_owned(),
                agent_id: Some("007".to_owned()),
                role: Some("case-officer".to_owned()),
                tags: Vec::new(),
            }),
        )
        .await;
        let _ = require(result, "Mission should be created");

        state
            .starting
            .lock()
            .unwrap()
            .insert(mission_id.to_string());
        let duplicate_start = start_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.to_string()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await;
        assert!(matches!(
            duplicate_start,
            Err(ApiErrorResponse(StatusCode::CONFLICT, _))
        ));
        state.starting.lock().unwrap().remove(mission_id.as_str());

        let start_task = tokio::spawn(start_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.to_string()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        ));
        tokio::time::timeout(
            std::time::Duration::from_millis(50),
            tokio::time::sleep(std::time::Duration::from_millis(1)),
        )
        .await
        .expect("slow AgentHandler start must not block the async runtime");
        let result = start_task.await.unwrap();
        let (status, Json(started)) = require(result, "mock AgentHandler should start");
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(
            started.provider_id.as_ref().map(RunId::as_str),
            Some("provider-id-007")
        );
        assert_eq!(started.mission.state, MissionState::Working);
        let selected_settings = state
            .missions
            .lock()
            .unwrap()
            .operation(mission_id.as_str())
            .unwrap();
        assert_eq!(selected_settings.handler_provider, "mock-agent");
        assert_eq!(selected_settings.model.as_deref(), Some("agent-model"));
        assert_eq!(selected_settings.effort.as_deref(), Some("low"));
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                let state = state
                    .missions
                    .lock()
                    .unwrap()
                    .get(mission_id.as_str())
                    .unwrap()
                    .state;
                if state == MissionState::Blocked {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("daemon should observe provider events without a client poll");

        let result = send_message(
            State(state.clone()),
            axum::extract::Path(mission_id.to_string()),
            Json(SendMessage {
                text: "continue".to_owned(),
            }),
        )
        .await;
        assert_eq!(
            require(result, "message should be accepted"),
            StatusCode::ACCEPTED
        );
        let result = interrupt_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.to_string()),
        )
        .await;
        let interrupted = require(result, "Mission should be interrupted").0;
        assert_eq!(interrupted.state, MissionState::Blocked);
        let result = interrupt_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.to_string()),
        )
        .await;
        let interrupted_again = require(result, "repeated interruption should be accepted").0;
        assert_eq!(interrupted_again.state, MissionState::Blocked);
        assert_eq!(interrupted_again.revision, interrupted.revision);

        state
            .missions
            .lock()
            .unwrap()
            .transition(mission_id.as_str(), MissionState::Working)
            .unwrap();
        state.runs.lock().unwrap().clear();
        let mut recovered = MissionStore::open(&mission_path).unwrap();
        let startup_recovery = recover_startup_missions(&mut recovered).unwrap();
        assert_eq!(startup_recovery, BTreeSet::from([mission_id.to_string()]));
        assert_eq!(
            recovered.get(mission_id.as_str()).unwrap().state,
            MissionState::Blocked
        );
        *state.missions.lock().unwrap() = recovered;
        *state.startup_recovery.lock().unwrap() = startup_recovery;
        schedule_recovered_once(&state).await;
        let resumed = state
            .missions
            .lock()
            .unwrap()
            .get(mission_id.as_str())
            .unwrap()
            .clone();
        assert!(state.startup_recovery.lock().unwrap().is_empty());
        assert_eq!(
            resumed.run_ids.last().map(RunId::as_str),
            Some("provider-id-007"),
        );
        assert!(matches!(
            resumed.state,
            MissionState::Working | MissionState::Done
        ));

        let mut event = None;
        for _ in 0..3 {
            let result = next_event(
                State(state.clone()),
                axum::extract::Path(mission_id.to_string()),
                axum::extract::Query(EventQuery {
                    timeout_ms: Some(3_000),
                }),
            )
            .await;
            let Json(next) = require(result, "Agent event should be read");
            let completed = next
                .event
                .as_ref()
                .is_some_and(|event| event.kind == "completed");
            event = Some(next);
            if completed {
                break;
            }
        }
        let event = event.expect("at least one Agent event should be available");
        assert_eq!(
            event.event.as_ref().map(|event| event.kind.as_str()),
            Some("completed")
        );
        // The Run ended done; the Mission waits for someone to verify it.
        assert_eq!(event.mission.state, MissionState::Verifying);
    }

    #[tokio::test]
    async fn shutdown_stops_event_workers_and_blocks_active_missions() {
        let mission_id = MissionId::try_new("mission-shutdown").unwrap();
        let run_id = RunId::try_new("provider-id-shutdown").unwrap();
        let mut missions = MissionStore::default();
        missions
            .create(
                mission_id.clone(),
                None,
                "stop cleanly".to_owned(),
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
        let run = Arc::new(Mutex::new(
            MockRun::new(run_id.clone(), "completed").into_object(),
        ));
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::default()),
            intake: Arc::new(FileRegistry::scratch()),
            missions: Arc::new(Mutex::new(missions)),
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
            stopping: Arc::new(AtomicBool::new(true)),
            event_pumps: Arc::new(Mutex::new(Vec::new())),
            clock: Clock::system(),
            vetting: Default::default(),
            models: Default::default(),
            checkouts: Default::default(),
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
        state.runs.lock().unwrap().insert(
            mission_id.to_string(),
            AgentOperation {
                handler_provider: "mock-agent".to_owned(),
                terminal_provider: "mock-terminal".to_owned(),
                working_directory: ".".to_owned(),
                environment: BTreeMap::new(),
                model: None,
                effort: None,
                cover: None,
                safe_house: None,
                run: run.clone(),
                watchdog: Watchdog::default(),
                exposure: ExposureGate::default(),
                gate: RunGate::default(),
                run_id: Some(run_id),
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

        spawn_event_pump(state.clone(), mission_id.to_string(), run);
        let event_pumps = std::mem::take(&mut *state.event_pumps.lock().unwrap());
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            for event_pump in event_pumps {
                event_pump.await.unwrap();
            }
        })
        .await
        .expect("event worker should stop promptly");

        assert!(state.runs.lock().unwrap().is_empty());
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get(mission_id.as_str())
                .unwrap()
                .state,
            MissionState::Blocked
        );
    }

    #[tokio::test]
    async fn terminal_prompt_blocks_and_new_output_resumes_the_mission() {
        let mission_id = MissionId::try_new("mission-terminal-prompt").unwrap();
        let run_id = RunId::try_new("provider-id-terminal-prompt").unwrap();
        let mut missions = MissionStore::default();
        missions
            .create(
                mission_id.clone(),
                None,
                "answer the terminal prompt".to_owned(),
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
        let run = Arc::new(Mutex::new(
            MockRun {
                run_id: run_id.clone(),
                events: Mutex::new(VecDeque::new()),
            }
            .into_object(),
        ));
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::default()),
            intake: Arc::new(FileRegistry::scratch()),
            missions: Arc::new(Mutex::new(missions)),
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
            checkouts: Default::default(),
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
        let monitor = Watchdog::with_limits(
            std::time::Duration::from_secs(5),
            std::time::Duration::ZERO,
            std::time::Duration::from_millis(20),
            1,
        );
        monitor.record_terminal_output(b"Continue? [y/N] ");
        state.runs.lock().unwrap().insert(
            mission_id.to_string(),
            AgentOperation {
                handler_provider: "mock-agent".to_owned(),
                terminal_provider: "mock-terminal".to_owned(),
                working_directory: ".".to_owned(),
                environment: BTreeMap::new(),
                model: None,
                effort: None,
                cover: None,
                safe_house: None,
                run: run.clone(),
                watchdog: monitor.clone(),
                exposure: ExposureGate::default(),
                gate: RunGate::default(),
                run_id: Some(run_id),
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

        spawn_event_pump_with_monitor(state.clone(), mission_id.to_string(), run, monitor.clone());
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                if state
                    .missions
                    .lock()
                    .unwrap()
                    .get(mission_id.as_str())
                    .unwrap()
                    .state
                    == MissionState::Blocked
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("prompt should block a quiet Mission");
        assert_eq!(
            wait_for_event(&state, mission_id.as_str()).await.kind,
            "blocked"
        );

        monitor.record_terminal_output(b"yes\n");
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                if state
                    .missions
                    .lock()
                    .unwrap()
                    .get(mission_id.as_str())
                    .unwrap()
                    .state
                    == MissionState::Working
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("new terminal output should resume a blocked Mission");
        assert_eq!(
            wait_for_event(&state, mission_id.as_str()).await.kind,
            "working"
        );

        monitor.record_terminal_output(b"retry\nretry\n");
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                if state
                    .missions
                    .lock()
                    .unwrap()
                    .get(mission_id.as_str())
                    .unwrap()
                    .state
                    == MissionState::Stalled
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("repeated terminal output should stall a looping Mission");
        let stalled = wait_for_event(&state, mission_id.as_str()).await;
        assert_eq!(stalled.kind, "stalled");
        assert_eq!(
            stalled.text.as_deref(),
            Some("no new terminal line for 0.0 seconds after repeated output")
        );
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                if !state.runs.lock().unwrap().contains_key(mission_id.as_str()) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("stalled Run should be removed after the event is published");

        let event_pumps = std::mem::take(&mut *state.event_pumps.lock().unwrap());
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            for event_pump in event_pumps {
                event_pump.await.unwrap();
            }
        })
        .await
        .expect("event worker should stop promptly");
    }

    /// A Run whose harness ends by a signal as soon as it is interrupted or closed, and says so, as
    /// one that takes a stop badly does.
    struct EndsBySignal {
        run: MockRun,
        /// Set as its end is read, when a service manager's signal reaches the Station with it.
        stops: Option<Arc<AtomicBool>>,
    }

    impl EndsBySignal {
        fn said(&self) {
            self.run.events.lock().unwrap().push_back(AgentEvent::new(
                "failed",
                Some("Claude Code was ended by signal 15 before completing the Run".to_owned()),
            ));
        }
    }

    impl AgentSession for EndsBySignal {
        fn session_id(&self) -> Result<Option<String>, ProviderError> {
            self.run.session_id()
        }

        fn send_message(&self, message: AgentMessage) -> Result<(), ProviderError> {
            self.run.send_message(message)
        }

        fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
            let event = self.run.next_event(timeout_ms)?;
            if let (Some(_), Some(stopping)) = (&event, &self.stops) {
                stopping.store(true, Ordering::Release);
            }
            Ok(event)
        }

        fn interrupt(&self) -> Result<(), ProviderError> {
            self.said();
            Ok(())
        }

        fn close(&self) -> Result<(), ProviderError> {
            self.said();
            Ok(())
        }
    }

    /// A harness that this Station ends (a cancel, an interrupt, a limit, its own stop) may end by a
    /// signal too: its Mission ends or waits as that act says, and is never a lost Run besides.
    #[tokio::test]
    async fn a_run_this_station_ends_is_never_a_lost_one_when_its_harness_ends_by_a_signal() {
        for (act, state_after) in [
            ("cancel", MissionState::Abandoned),
            ("interrupt", MissionState::Blocked),
            ("limit", MissionState::Blocked),
            ("stop", MissionState::Blocked),
        ] {
            let mission = format!("signal-after-{act}");
            let (state, run) = mock_run_state(&mission, RunGate::default(), None, VecDeque::new());
            *run.lock().unwrap() = EndsBySignal {
                run: MockRun {
                    run_id: RunId::try_new("provider-id-quiet").unwrap(),
                    events: Mutex::default(),
                },
                stops: (act == "stop").then(|| state.stopping.clone()),
            }
            .into_object();
            spawn_event_pump(state.clone(), mission.clone(), run.clone());
            let path = axum::extract::Path(mission.clone());
            match act {
                "cancel" => {
                    let abandon = TransitionMission {
                        state: MissionState::Abandoned,
                    };
                    let _ = transition_mission(State(state.clone()), path, Json(abandon))
                        .await
                        .unwrap_or_else(|refused| panic!("{}", refused.1.0.error));
                }
                "interrupt" => {
                    let _ = interrupt_mission(State(state.clone()), path)
                        .await
                        .unwrap_or_else(|refused| panic!("{}", refused.1.0.error));
                }
                "limit" => medical::stop_for_budget(&state, &mission, &run),
                _ => run.lock().unwrap().interrupt().unwrap(),
            }
            let pumps = std::mem::take(&mut *state.event_pumps.lock().unwrap());
            for pump in pumps {
                tokio::time::timeout(Duration::from_secs(10), pump)
                    .await
                    .unwrap_or_else(|_| panic!("{act}: the pump goes on"))
                    .unwrap();
            }
            let kinds = queued_kinds(&state, &mission);
            assert!(!kinds.iter().any(|kind| kind == "lost"), "{act}: {kinds:?}");
            assert_eq!(
                state.missions.lock().unwrap().get(&mission).unwrap().state,
                state_after,
                "{act}"
            );
        }
    }

    #[test]
    fn run_gate_gives_an_operator_the_lock_before_the_next_poll() {
        let run = Arc::new(Mutex::new(()));
        let gate = RunGate::default();
        let stop = Arc::new(AtomicBool::new(false));
        let polls = Arc::new(AtomicUsize::new(0));
        let poller = {
            let (run, gate, stop, polls) = (run.clone(), gate.clone(), stop.clone(), polls.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    gate.yield_to_operator();
                    let _poll = run.lock().unwrap();
                    polls.fetch_add(1, Ordering::AcqRel);
                    std::thread::sleep(Duration::from_millis(50));
                }
            })
        };
        // Counted, not timed: once the poller is polling, the operator gets the lock before more
        // than the poll in progress and one the poller had already begun waiting for.
        while polls.load(Ordering::Acquire) == 0 {
            std::thread::yield_now();
        }
        let before = polls.load(Ordering::Acquire);
        drop(gate.lock(&run).unwrap());
        let after = polls.load(Ordering::Acquire);
        stop.store(true, Ordering::Release);
        poller.join().unwrap();
        assert!(
            after <= before + 1,
            "the poller took the lock {} times before the operator did",
            after - before
        );
    }

    #[tokio::test]
    async fn operator_message_does_not_revive_a_closing_run() {
        let gate = RunGate::default();
        let (state, _run) = quiet_run_state("mission-closing", gate.clone());
        gate.close();
        state
            .missions
            .lock()
            .unwrap()
            .transition("mission-closing", MissionState::Stalled)
            .unwrap();
        assert_eq!(
            send_message(
                State(state.clone()),
                axum::extract::Path("mission-closing".to_owned()),
                Json(SendMessage {
                    text: "continue".to_owned(),
                }),
            )
            .await
            .unwrap(),
            StatusCode::ACCEPTED
        );
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-closing")
                .unwrap()
                .state,
            MissionState::Stalled
        );
    }

    #[test]
    fn station_workdirs_are_isolated_and_outside_the_checkout() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("ai6-operation-worktree-{unique}"));
        let checkout = root.join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            root.join("operations.toml"),
            format!(
                "[operation.G]\nname = \"project\"\npath = {:?}\nworkspace = {{ provider = \"mock-safehouse\", settings = {{ branch = \"{{operation}}/{{id}}-{{slug}}\" }} }}\n",
                checkout.to_string_lossy()
            ),
        )
        .unwrap();
        let roster = Roster::read_dir(&root).unwrap();
        let plugins = test_plugins();
        let mission = MissionStore::default()
            .create(
                MissionId::try_new("mission-4").unwrap(),
                Some("G".to_owned()),
                "Inspect service".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        let area = resolve_working_area(
            &roster,
            &plugins,
            Some("G"),
            None,
            Some(&root.join("state")),
            &mission,
            None,
            false,
        )
        .unwrap();
        let house = area.safe_house.unwrap();
        assert_eq!(area.path, house.path().to_string_lossy());
        assert!(house.path().is_dir());
        assert!(house.path().starts_with(root.join("state")));
        assert!(!house.path().starts_with(&checkout));
        assert_eq!(house.branch(), Some("G/mission-4-Inspect service"));
        assert!(house.is_isolated() && house.supports_history());
        assert!(house.changes().unwrap().is_empty());
        let audit = station_cover_audit(&roster, Some("G"), Some(&house))
            .unwrap()
            .unwrap();
        assert_eq!(audit.base, "base0");
        assert!(!house.finish().unwrap().kept);
        assert!(!house.path().exists());

        let refused = resolve_working_area(
            &roster,
            &plugins,
            Some("G"),
            Some(checkout.to_str().unwrap()),
            Some(&root.join("state")),
            &mission,
            None,
            false,
        );
        assert!(refused.is_err(), "isolated workdirs are allocated by AI6");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_operation_that_allows_a_rewritten_base_tells_its_safe_house_and_the_default_does_not() {
        let root = tempfile::tempdir().unwrap();
        let checkout = root.path().join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            root.path().join("operations.toml"),
            format!(
                "[operation.G]\npath = {0:?}\nworkspace = {{ provider = \"mock-safehouse\" }}\n\
                 [operation.R]\npath = {0:?}\nworkspace = {{ provider = \"mock-safehouse\", \
                 settings = {{ allow_rewritten_base = true }} }}\n",
                checkout.to_string_lossy()
            ),
        )
        .unwrap();
        let roster = Roster::read_dir(root.path()).unwrap();
        let plugins = test_plugins();
        for (operation, id, relaxed) in [
            ("G", "mission-strict", false),
            ("R", "mission-relaxed", true),
        ] {
            let mission = MissionStore::default()
                .create(
                    MissionId::try_new(id).unwrap(),
                    Some(operation.to_owned()),
                    "Inspect".to_owned(),
                    Some("007".to_owned()),
                    None,
                )
                .unwrap();
            resolve_working_area(
                &roster,
                &plugins,
                Some(operation),
                None,
                Some(&root.path().join("state")),
                &mission,
                None,
                false,
            )
            .unwrap();
            let told = SAFE_HOUSE_RELAXED.lock().unwrap();
            assert_eq!(
                told.iter()
                    .rev()
                    .find(|(mission, _)| mission == id)
                    .map(|(_, flag)| *flag),
                Some(relaxed),
                "{operation}"
            );
        }
    }

    #[test]
    fn a_standing_mission_whose_safe_house_cannot_resume_rolls_to_a_fresh_one() {
        let root = tempfile::tempdir().unwrap();
        let checkout = root.path().join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            root.path().join("operations.toml"),
            format!(
                "[operation.G]\npath = {:?}\nworkspace = {{ provider = \"mock-safehouse\" }}\n",
                checkout.to_string_lossy()
            ),
        )
        .unwrap();
        let roster = Roster::read_dir(root.path()).unwrap();
        let plugins = test_plugins();
        let mut mission = MissionStore::default()
            .create(
                MissionId::try_new("mission-roll").unwrap(),
                Some("G".to_owned()),
                "Nightly".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        mission.safe_house = Some(SafeHouseReport {
            path: root.path().join("vanished").to_string_lossy().into_owned(),
            branch: Some("old".to_owned()),
            base: Some("base0".to_owned()),
            kept: true,
            changes: Vec::new(),
        });
        let state = root.path().join("state");
        let area = |roll_over| {
            resolve_working_area(
                &roster,
                &plugins,
                Some("G"),
                None,
                Some(&state),
                &mission,
                None,
                roll_over,
            )
        };

        let stuck = area(false)
            .err()
            .expect("a safe house that cannot resume is refused");
        assert!(
            stuck.reason.contains("No such file or directory"),
            "{}",
            stuck.reason
        );
        let fresh = area(true).unwrap().safe_house.unwrap();
        assert!(fresh.path().starts_with(&state) && fresh.path().is_dir());
        assert!(!fresh.path().ends_with("vanished"));

        // The move is recorded: why, from where, and that nothing was removed.
        let rolled = fresh.rollover().expect("the rollover is recorded");
        assert_eq!(
            rolled.cause,
            crate::directorates::registry::runs::RolloverCause::Missing
        );
        assert!(rolled.abandoned.ends_with("vanished") && !rolled.kept);
        assert!(rolled.reason.contains("No such file or directory"));
        assert_eq!(rolled.now, fresh.path().to_string_lossy());

        // A directory that is there but is refused is told apart, and stays where it is.
        let left = root.path().join("vanished");
        fs::create_dir_all(&left).unwrap();
        fs::write(left.join("unsaved.txt"), "work").unwrap();
        let refused = area(true).unwrap().safe_house.unwrap();
        let rolled = refused.rollover().unwrap();
        assert_eq!(
            rolled.cause,
            crate::directorates::registry::runs::RolloverCause::Refused
        );
        assert!(rolled.kept);
        assert!(
            left.join("unsaved.txt").is_file(),
            "a rollover deletes nothing"
        );

        // A Mission with nothing kept just opens: no rollover.
        let mut unkept = mission.clone();
        unkept.safe_house = None;
        let opened = resolve_working_area(
            &roster,
            &plugins,
            Some("G"),
            None,
            Some(&state),
            &unkept,
            None,
            true,
        )
        .unwrap();
        assert!(opened.safe_house.unwrap().rollover().is_none());
    }

    #[test]
    fn a_workspace_without_a_provider_works_in_place_and_has_no_cover_audit() {
        let root = tempfile::tempdir().unwrap();
        let checkout = root.path().join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            root.path().join("operations.toml"),
            format!("[operation.G]\npath = {:?}\n", checkout.to_string_lossy()),
        )
        .unwrap();
        let roster = Roster::read_dir(root.path()).unwrap();
        let mission = MissionStore::default()
            .create(
                MissionId::try_new("mission-5").unwrap(),
                Some("G".to_owned()),
                "Inspect".to_owned(),
                None,
                None,
            )
            .unwrap();
        let area = resolve_working_area(
            &roster,
            &test_plugins(),
            Some("G"),
            None,
            None,
            &mission,
            None,
            false,
        )
        .unwrap();
        assert_eq!(area.path, checkout.to_string_lossy());
        assert!(area.safe_house.is_none());
        assert!(
            station_cover_audit(&roster, Some("G"), area.safe_house.as_ref())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_provider_without_history_leaves_cover_not_checkable() {
        let root = tempfile::tempdir().unwrap();
        let checkout = root.path().join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            root.path().join("operations.toml"),
            format!(
                "[operation.G]\npath = {:?}\nworkspace = {{ provider = \"mock-plain\", settings = {{ isolate = false }} }}\n",
                checkout.to_string_lossy()
            ),
        )
        .unwrap();
        let roster = Roster::read_dir(root.path()).unwrap();
        let mission = MissionStore::default()
            .create(
                MissionId::try_new("mission-6").unwrap(),
                Some("G".to_owned()),
                "Inspect".to_owned(),
                None,
                None,
            )
            .unwrap();
        let area = resolve_working_area(
            &roster,
            &test_plugins(),
            Some("G"),
            None,
            None,
            &mission,
            None,
            false,
        )
        .unwrap();
        let house = area.safe_house.unwrap();
        assert_eq!(area.path, checkout.to_string_lossy());
        assert!(!house.is_isolated() && !house.supports_history());
        let audit = station_cover_audit(&roster, Some("G"), Some(&house))
            .unwrap()
            .unwrap();
        assert!(audit.base.is_empty());
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_green_ink_credential_is_revoked_once_its_approval_is_revoked_or_expires() {
        let root = tempfile::tempdir().unwrap();
        let theater_root = tempfile::tempdir().unwrap();
        fs::create_dir_all(theater_root.path().join("work")).unwrap();
        let (mut state, _) = remote_hands_state(root.path(), theater_root.path(), phone());
        let mission_id = format!("credential-lapse-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "release the build".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        state
            .missions
            .lock()
            .unwrap()
            .record_loadouts(&mission_id, &["007".to_owned()])
            .unwrap();
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(credential_loadouts())
            .build();
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.clone()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;

        let now = state.clock.now();
        for (round, lapse) in ["revoked", "expired"].into_iter().enumerate() {
            let request = crate::directorates::registry::approvals::ApprovalRequest::try_new(
                "G",
                MissionId::try_new(&mission_id).unwrap(),
                RunId::try_new("provider-id-remote").unwrap(),
                "007",
                crate::ActionScope::try_new("release", format!("tag v1.{round}.0")).unwrap(),
                "ship it",
                lapse,
                &Default::default(),
            )
            .unwrap()
            .expiring(now as f64, Duration::from_secs(600));
            state.intake.request_approval(&request).unwrap();
            state
                .intake
                .decide_approval(
                    "G",
                    &request.id,
                    &crate::Ruling::approve("operator", 1, now as f64, now as f64 + 600.0),
                )
                .unwrap();
            let _ = resume_mission(
                State(state.clone()),
                axum::extract::Path(mission_id.clone()),
                Json(ResumeMission {
                    message: Some("release it".to_owned()),
                    environment: BTreeMap::new(),
                }),
            )
            .await
            .unwrap_or_else(|error| panic!("resume failed: {:?}", error.1.0.error));
            wait_for_state(&state, &mission_id, MissionState::Blocked).await;
            let issued = |state: &DaemonState| state.station.credentials.issued_for(&mission_id);
            assert!(
                issued(&state).contains(&"release-token".to_owned()),
                "{lapse}"
            );

            let before = revoked_for(&mission_id);
            credentials::revoke_lapsed(&state);
            assert_eq!(
                revoked_for(&mission_id),
                before,
                "a live approval keeps its credential"
            );
            if lapse == "revoked" {
                state
                    .intake
                    .revoke_approval(
                        "G",
                        &request.id,
                        &crate::directorates::registry::approvals::Revocation::new(
                            "operator",
                            now as f64 + 1.0,
                            None,
                        ),
                    )
                    .unwrap();
            } else {
                let later = now + 601;
                state.clock = Clock(Arc::new(move || later));
            }
            credentials::revoke_lapsed(&state);
            assert_eq!(
                revoked_for(&mission_id),
                before + 1,
                "the {lapse} approval's lease is revoked at the backend"
            );
            assert_eq!(
                issued(&state),
                ["forge-token"],
                "only the green ink credential goes"
            );
            assert!(
                state
                    .intake
                    .timeline_events("G")
                    .unwrap()
                    .iter()
                    .any(|event| event.kind == "credential"
                        && event.action == "revoked"
                        && event.detail.get(TimelineDetailKey::Approval) == Some(&request.id)),
                "{lapse}"
            );
        }
        state.stopping.store(true, Ordering::Release);
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_green_ink_credential_needs_an_approval_of_its_target_and_is_leased_once_ever() {
        let root = tempfile::tempdir().unwrap();
        let theater_root = tempfile::tempdir().unwrap();
        fs::create_dir_all(theater_root.path().join("work")).unwrap();
        let (mut state, _) = remote_hands_state(root.path(), theater_root.path(), phone());
        let mission_id = format!("credential-target-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "release the build".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        state
            .missions
            .lock()
            .unwrap()
            .record_loadouts(&mission_id, &["007".to_owned()])
            .unwrap();
        let catalog = || -> crate::directorates::q::LoadoutCatalog {
            crate::directorates::q::LoadoutCatalog::from_text(
                crate::bootstrap::format::Format::Toml,
                "[loadout.007]\nsecrets = [\"release-token\"]\n\n\
             [secret.release-token]\nenv = \"RELEASE_TOKEN\"\ngreen_ink = true\n\
             kinds = [\"release\"]\ntargets = [\"tag v1.*\"]\n",
            )
            .unwrap()
            .into_builder()
            .default_secret_provider("fake-secrets")
            .build()
        };
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(catalog())
            .build();
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.clone()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let resume = |state: DaemonState| {
            let mission_id = mission_id.clone();
            async move {
                let _ = resume_mission(
                    State(state.clone()),
                    axum::extract::Path(mission_id.clone()),
                    Json(ResumeMission {
                        message: Some("carry on".to_owned()),
                        environment: BTreeMap::new(),
                    }),
                )
                .await
                .unwrap_or_else(|error| panic!("resume failed: {:?}", error.1.0.error));
                wait_for_state(&state, &mission_id, MissionState::Blocked).await;
                RECORDED_RESUMES
                    .lock()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|request| request.mission_id.as_str() == mission_id)
                    .map(|request| request.environment.contains_key("RELEASE_TOKEN"))
                    .unwrap()
            }
        };
        let approve = |target: &str, key: &str| {
            let now = state.clock.now() as f64;
            let request = crate::directorates::registry::approvals::ApprovalRequest::try_new(
                "G",
                MissionId::try_new(&mission_id).unwrap(),
                RunId::try_new("provider-id-remote").unwrap(),
                "007",
                crate::ActionScope::try_new("release", target).unwrap(),
                "ship it",
                key,
                &Default::default(),
            )
            .unwrap()
            .expiring(now, Duration::from_secs(600));
            state.intake.request_approval(&request).unwrap();
            state
                .intake
                .decide_approval(
                    "G",
                    &request.id,
                    &crate::Ruling::approve("operator", 1, now, now + 600.0),
                )
                .unwrap();
        };

        approve("tag v2.0.0", "release-2");
        assert!(
            !resume(state.clone()).await,
            "an approval of another target does not unlock it"
        );
        approve("tag v1.4.0", "release-1");
        assert!(resume(state.clone()).await);

        // A restarted Station holds nothing in memory; the Registry remembers the use.
        state.station.credentials = credentials::CredentialDesk::builder()
            .catalog(catalog())
            .build();
        assert!(
            !resume(state.clone()).await,
            "the same approval does not lease it again after a restart"
        );
        state.stopping.store(true, Ordering::Release);
    }

    #[test]
    fn green_ink_secrets_without_targets_or_from_the_stations_own_files_are_outside_the_default_policy()
     {
        let loose = crate::directorates::q::LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\nsecrets = [\"release\"]\n[secret.release]\ngreen_ink = true\n",
        )
        .unwrap();
        let mut facts = crate::directorates::m::policies::StationFacts::default();
        facts.secrets = crate::directorates::m::policies::facts::SecretFacts::of(&loose, None);
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_facts(&facts)
            .unwrap();
        assert!(
            findings
                .iter()
                .any(|f| f.key == "secrets.green_ink_unlocked_by_any_target"),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|f| f.key == "secrets.green_ink_from_station_files"),
            "{findings:?}"
        );
        let tight = crate::directorates::q::LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\nsecrets = [\"release\"]\n[secret.release]\ngreen_ink = true\ntargets = [\"tag v*\"]\noperations = [\"G\"]\n",
        )
        .unwrap()
        .into_builder()
        .default_secret_provider("fake-secrets")
        .build();
        let tight_facts = crate::directorates::m::policies::StationFacts {
            secrets: crate::directorates::m::policies::facts::SecretFacts::of(&tight, None),
            ..Default::default()
        };
        assert!(
            crate::directorates::m::policies::EffectivePolicy::shipped_default()
                .judge_facts(&tight_facts)
                .unwrap()
                .is_empty()
        );
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_remote_hands_command_waits_for_green_ink_at_the_station() {
        let root = tempfile::tempdir().unwrap();
        let theater_root = tempfile::tempdir().unwrap();
        fs::create_dir_all(theater_root.path().join("work")).unwrap();
        let (state, _) = remote_hands_state(root.path(), theater_root.path(), phone());
        let mission_id = format!("theater-gate-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "push the release".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.clone()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::from([(
                    crate::directorates::section_00::gate::GATE_PROGRAM_ENV.to_owned(),
                    "/tmp/always-allow".to_owned(),
                )]),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let environment = RECORDED_STARTS
            .lock()
            .unwrap()
            .iter()
            .find(|request| request.mission_id.as_str() == mission_id)
            .map(|request| request.environment.clone())
            .expect("the handler was started");
        assert!(
            !environment.contains_key(crate::directorates::section_00::gate::GATE_PROGRAM_ENV),
            "a request cannot choose the gate program"
        );

        let run = |arguments: serde_json::Value| {
            let environment = environment.clone();
            async move { call_theater_tool(&environment, "exec", arguments).await }
        };
        for arguments in [
            serde_json::json!({ "program": "sh", "args": ["-c", "cd /work && git push origin refs/heads/main"] }),
            serde_json::json!({ "program": "git", "args": ["push", "origin", "refs/heads/main"] }),
        ] {
            let (failed, held) = run(arguments.clone()).await;
            assert!(
                failed && held.contains("is filed") && held.contains("origin:refs/heads/main"),
                "{arguments}: {held}"
            );
        }
        let (_, ran) = run(
            serde_json::json!({ "program": "git", "args": ["push", "origin", "refs/heads/ai6/work"] }),
        )
        .await;
        assert!(
            !ran.contains("is filed"),
            "a Mission branch needs no green ink: {ran}"
        );

        let now = state.clock.now() as f64;
        let request = crate::directorates::registry::approvals::ApprovalRequest::try_new(
            "G",
            MissionId::try_new(&mission_id).unwrap(),
            RunId::try_new("provider-id-remote").unwrap(),
            "007",
            crate::ActionScope::try_new("push", "origin:main").unwrap(),
            "release 2.0",
            "theater-push",
            &Default::default(),
        )
        .unwrap()
        .expiring(now, Duration::from_secs(600));
        state.intake.request_approval(&request).unwrap();
        state
            .intake
            .decide_approval(
                "G",
                &request.id,
                &crate::Ruling::approve("operator", 1, now, now + 600.0),
            )
            .unwrap();
        let (_, ran) = run(
            serde_json::json!({ "program": "git", "args": ["push", "origin", "refs/heads/main"] }),
        )
        .await;
        assert!(
            !ran.contains("is filed"),
            "the approval covers it, so the gate lets it through: {ran}"
        );
        state.stopping.store(true, Ordering::Release);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_station_that_shuts_down_leaves_its_runner_run_running() {
        let root = tempfile::tempdir().unwrap();
        let runner_dir = root.path().join("runner");
        let _runner = start_test_runner(&runner_dir).await;
        let state = runner_station(root.path(), &runner_dir);
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        wait_for_event(&state, "mission-1").await;
        let key = state
            .missions
            .lock()
            .unwrap()
            .operation("mission-1")
            .and_then(|manifest| manifest.runner)
            .unwrap();

        state.stopping.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(60), async {
            while state.runs.lock().unwrap().contains_key("mission-1") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the event pump lets go of the Run");
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .state,
            MissionState::Working,
            "the Mission stays Working, so the next start re-attaches"
        );
        let link = RunnerLink::local(runner_dir, PathBuf::from("unused"));
        let report = link.status(&key).unwrap().unwrap();
        assert!(!report.ended, "the runner's harness is not stopped");
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_runner_reached_through_a_transport_keeps_its_run_across_a_dropped_link() {
        let root = tempfile::tempdir().unwrap();
        let runner_dir = root.path().join("runner");
        let _runner = start_test_runner(&runner_dir).await;
        let work = root.path().join("work");
        fs::create_dir_all(&work).unwrap();
        let theater = Theater::new(
            "box",
            TheaterAccess::Transport(crate::TransportAccess::new("shell")),
        )
        .workdir(work.to_string_lossy().into_owned())
        .runner(crate::RunnerSettings::default());
        let (state, link, forwards) =
            shell_station(root.path(), theater, "mock-drip", Some(&runner_dir));

        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        assert!(
            state
                .missions
                .lock()
                .unwrap()
                .operation("mission-1")
                .unwrap()
                .runner
                .is_some()
        );

        let (ticks, completed) =
            ticks_across_a_dropped_link(&state, &link, 5, DRIP_INTERVAL * 12).await;
        assert!(completed);
        assert_eq!(
            ticks,
            (1..=DRIP_TICKS).collect::<Vec<_>>(),
            "the runner kept the events spooled while the link was down"
        );
        wait_for_done(&state, "mission-1").await;
        assert_eq!(
            forwards.load(Ordering::Acquire),
            0,
            "a runner's Run reaches its Cables over the runner's connection, with no forward"
        );
    }

    #[tokio::test]
    async fn a_wait_for_an_event_is_at_most_the_setting() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-agent\"\n");
        let mut limits = state.station.limits().clone();
        limits.api.event_wait = crate::Seconds(Duration::from_millis(50));
        state.station = state.station.clone().into_builder().limits(limits).build();
        let mission_id = MissionId::try_new("mission-quiet").unwrap();
        state
            .missions
            .lock()
            .unwrap()
            .create(
                mission_id.clone(),
                None,
                "say nothing".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        let answer = tokio::time::timeout(
            Duration::from_secs(10),
            next_event(
                State(state.clone()),
                axum::extract::Path(mission_id.to_string()),
                axum::extract::Query(EventQuery {
                    timeout_ms: Some(25_000),
                }),
            ),
        )
        .await
        .expect("it answers once the setting's wait is over");
        assert!(require(answer, "a quiet Mission answers").0.event.is_none());
    }
}
