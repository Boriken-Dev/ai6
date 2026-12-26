//! The end of a Mission's Run: the outcome, the budget, the audit and the resources released.

use super::*;

pub(super) fn is_terminal_state(state: MissionState) -> bool {
    matches!(
        state,
        MissionState::Done | MissionState::Failed | MissionState::Blown | MissionState::Abandoned
    )
}

pub(super) struct FinishOutcome {
    pub(super) cover_blown: bool,
    pub(super) fail_on_blow: bool,
    pub(super) failure: Option<String>,
    #[cfg(feature = "publisher")]
    pub(super) telemetry: Option<Arc<RunTelemetry>>,
}

pub(super) fn finish_operation(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    grader: Option<&crate::directorates::registry::trials::TrialGrader>,
) -> Option<FinishOutcome> {
    let operation = state.runs.lock().ok().and_then(|mut runs| {
        if runs
            .get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, run))
        {
            runs.remove(mission_id)
                .inspect(|operation| operation.gate.close())
        } else {
            None
        }
    });
    let operation = operation?;
    credentials::release(state, mission_id);
    if let Ok(run) = operation.run.lock() {
        let _ = run.close();
    }
    // The harness ended by itself: the runner has nothing of this Mission to stop, and a cancel
    // asked for later must not wait on it.
    if operation.runner.is_some()
        && let Ok(mut missions) = state.missions.lock()
        && let Some(mut manifest) = missions.operation(mission_id)
    {
        manifest.runner = None;
        let _ = missions.set_operation(mission_id, manifest);
    }

    let mut failure = None;
    let mut cover_blown = false;
    let mut fail_on_blow = false;
    if let Some(audit) = &operation.cover {
        fail_on_blow = audit.fail_on_blow;
        match audit_cover(
            state,
            mission_id,
            audit,
            operation.safe_house.as_ref(),
            operation.model.as_deref(),
        ) {
            Ok(blown) => cover_blown = blown,
            Err(error) => failure = Some(format!("cover audit failed: {error}")),
        }
    }

    if grader.is_some() {
        // The container is gone before its workspace is read, so nothing in it can change a
        // file between the check and the read, or outlive the grade.
        ephemeral::destroy_for_mission(state, mission_id, "its trial ended");
    }
    if let Some(safe_house) = operation.safe_house.filter(SafeHouse::is_isolated) {
        if let Some(grader) = grader {
            let passed = trials::grade(safe_house.path(), grader);
            if let Err(error) = state
                .missions
                .lock()
                .map_err(|_| "Mission book lock was poisoned".to_owned())
                .and_then(|mut missions| {
                    missions
                        .grade_trial(mission_id, passed)
                        .map_err(|error| format!("{error:?}"))
                })
            {
                failure = Some(format!("trial grade could not be persisted: {error}"));
            }
        }
        match safe_house.finish() {
            Ok(report) => {
                if let Ok(mut missions) = state.missions.lock() {
                    if let Err(error) = missions.set_safe_house(mission_id, report) {
                        failure.get_or_insert_with(|| {
                            format!("safe-house report could not be persisted: {error:?}")
                        });
                    }
                } else {
                    failure.get_or_insert_with(|| "Mission book lock was poisoned".to_owned());
                }
            }
            Err(error) => {
                failure.get_or_insert_with(|| format!("safe-house finalization failed: {error}"));
            }
        }
    }

    Some(FinishOutcome {
        cover_blown,
        fail_on_blow,
        failure,
        #[cfg(feature = "publisher")]
        telemetry: operation.telemetry,
    })
}

pub(super) fn finish_trial_budget(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    if let Ok(harness) = run.lock() {
        let _ = harness.interrupt();
    }
    let finished = finish_operation(state, mission_id, run, None);
    publish_finished_event(
        state,
        mission_id,
        AgentEvent {
            kind: "failed".to_owned(),
            text: Some(
                "trial budget reached (tokens, turns or time), or the handler did not report usage"
                    .to_owned(),
            ),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        },
        finished,
    );
}

/// Checks the commits in `safe_house` against the Operation's cover policy and keeps the report on
/// the Mission; whether the cover was blown.
pub(super) fn audit_cover(
    state: &DaemonState,
    mission_id: &str,
    audit: &CoverAudit,
    safe_house: Option<&SafeHouse>,
    model: Option<&str>,
) -> Result<bool, String> {
    let cover = state
        .roster
        .cover(&audit.policy)
        .map_err(|error| error.to_string())?;
    let safe_house =
        safe_house.ok_or_else(|| "no safe house to read the Mission's changes from".to_owned())?;
    // Without history there is nothing to inspect: report that, never a pass.
    let checkable = safe_house.supports_history();
    let commits = if checkable {
        safe_house.changes().map_err(|error| error.to_string())?
    } else {
        Vec::new()
    };
    let violations =
        cover.check_commits(&commits, audit.identity.as_ref(), model.unwrap_or_default());
    let report = CoverReport {
        policy: audit.policy.clone(),
        commits: commits.len(),
        checkable,
        blown: !violations.is_empty(),
        violations,
    };
    let blown = report.blown;
    state
        .missions
        .lock()
        .map_err(|_| "Mission book lock was poisoned".to_owned())?
        .set_cover_report(mission_id, report)
        .map_err(|error| format!("cover report could not be persisted: {error:?}"))?;
    Ok(blown)
}

pub(super) fn publish_finished_event(
    state: &DaemonState,
    mission_id: &str,
    event: AgentEvent,
    finished: Option<FinishOutcome>,
) {
    // Nothing was finished: the Run is no longer the Mission's, and whoever took it over says
    // how the Mission goes on. A resume's new harness may be running by now.
    let Some(finished) = finished else {
        return;
    };
    let cover_blown = finished.cover_blown;
    let event = apply_finish_outcome(event, &finished);
    let event = if state.missions.lock().ok().is_some_and(|missions| {
        missions
            .get(mission_id)
            .is_some_and(|mission| mission.trial.is_some())
    }) {
        event
    } else {
        verdicts::hold_unapproved(state, mission_id, event)
    };
    // What the Mission's state follows; the queued event stays what the harness said.
    let settled = verification::verify_done(state, mission_id, event.clone());
    #[cfg(feature = "publisher")]
    if let Some(telemetry) = finished.telemetry {
        let (name, reason) = match settled.kind.as_str() {
            "completed" => (Some("done"), None),
            "failed" | "blown" => (
                Some("failed"),
                denied_reason(state, mission_id).or_else(|| order_reason(state, mission_id)),
            ),
            verdicts::HELD_EVENT => (Some("held"), Some(verdicts::NO_APPROVAL_CODE)),
            verification::VERIFYING_EVENT => (Some("verifying"), None),
            _ => (None, None),
        };
        if let Some(name) = name {
            telemetry.publish_lifecycle_for(name, reason);
        }
    }
    // What the Mission owes is recorded, and its probes started, before it stands `verifying`, so
    // whoever sees it there sees a run that is already being read back.
    if settled.kind == verification::VERIFYING_EVENT {
        verification::begin(state, mission_id);
    }
    apply_event_state(state, mission_id, &settled);
    queue_event(state, mission_id, event);
    if cover_blown {
        medical::report_incident(state, mission_id, IncidentKind::Blown);
    }
}

/// A failed Run's words, with what its login did under it when that may be why.
pub(super) fn with_login_note(
    state: &DaemonState,
    mission_id: &str,
    mut event: AgentEvent,
) -> AgentEvent {
    if event.kind == "failed"
        && let Some(note) = logins::stale_note(state, mission_id)
    {
        event.text = Some(match event.text.take() {
            Some(text) => format!("{text}\n{note}"),
            None => note,
        });
    }
    event
}

pub(super) fn apply_finish_outcome(mut event: AgentEvent, finished: &FinishOutcome) -> AgentEvent {
    if let Some(failure) = &finished.failure {
        event.kind = "failed".to_owned();
        event.text = Some(failure.clone());
    } else if finished.cover_blown && finished.fail_on_blow {
        event.kind = "blown".to_owned();
        event.text = Some("cover blown".to_owned());
    }
    event
}

pub(super) fn stop_operation(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    let operation = state.runs.lock().ok().and_then(|mut runs| {
        if runs
            .get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, run))
        {
            runs.remove(mission_id)
                .inspect(|operation| operation.gate.close())
        } else {
            None
        }
    });
    let Some(operation) = operation else {
        return;
    };
    credentials::release(state, mission_id);
    // A runner keeps the harness going without this Station; the Mission stays Working, so the
    // next start re-attaches to it.
    if let Some(runner) = &operation.runner {
        runner.detached.store(true, Ordering::Release);
        tracing::info!(
            "Mission {mission_id:?} keeps running on its runner (Run {:?})",
            runner.key
        );
        return;
    }
    if let Ok(run) = operation.run.lock() {
        let _ = run.interrupt();
        let _ = run.close();
    }
    let blocked = if let Ok(mut missions) = state.missions.lock()
        && missions
            .get(mission_id)
            .is_some_and(|mission| mission.state == MissionState::Working)
    {
        missions
            .transition(mission_id, MissionState::Blocked)
            .is_ok()
    } else {
        false
    };
    #[cfg(feature = "publisher")]
    if blocked && let Some(telemetry) = &operation.telemetry {
        telemetry.publish_lifecycle("blocked");
    }
    #[cfg(not(feature = "publisher"))]
    let _ = blocked;
}

/// Removes what the Mission's overlays kept for it where it ran, when it was issued any.
async fn forget_overlays(state: &DaemonState, mission_id: &str) {
    let Some(manifest) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.operation(mission_id))
        .filter(|manifest| !manifest.overlays.is_empty())
    else {
        return;
    };
    let theater = manifest
        .theater_id
        .unwrap_or_else(|| LOCAL_THEATER.to_owned());
    let here = manifest.mode == ExecutionMode::Field
        && state
            .transports
            .theater(&theater)
            .is_none_or(|known| known.access == TheaterAccess::Local);
    let (worker, mission) = (state.clone(), mission_id.to_owned());
    let _ = tokio::task::spawn_blocking(move || {
        overlay_desk::forget(&worker, &mission, &theater, here);
    })
    .await;
}

pub(super) async fn finalize_mission_resources(
    state: &DaemonState,
    mission_id: &str,
    interrupt: bool,
    was_final: bool,
) -> Result<(), ApiErrorResponse> {
    let operation = state
        .runs
        .lock()
        .map_err(|_| internal_error())?
        .remove(mission_id)
        .inspect(|operation| operation.gate.close());
    credentials::release(state, mission_id);
    forget_overlays(state, mission_id).await;
    let Some(operation) = operation else {
        if !was_final {
            finish_left_safe_house(state, mission_id).await;
        }
        return Ok(());
    };
    let report = tokio::task::spawn_blocking(move || {
        let run = operation
            .run
            .lock()
            .map_err(|_| "Run lock was poisoned".to_owned())?;
        if interrupt {
            run.interrupt()
                .map_err(|error| format!("provider interrupt failed: {error}"))?;
        }
        run.close()
            .map_err(|error| format!("provider close failed: {error}"))?;
        drop(run);
        operation
            .safe_house
            .filter(SafeHouse::is_isolated)
            .map(|safe_house| safe_house.finish().map_err(|error| error.to_string()))
            .transpose()
    })
    .await
    .map_err(|error| runtime_error(format!("provider close worker failed: {error}")))?
    .map_err(runtime_error)?;
    let Some(report) = report else {
        return Ok(());
    };
    state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .set_safe_house(mission_id, report)
        .map_err(mission_error)?;
    Ok(())
}

/// Opens again the safe house of a Mission with no live Run, when it left one: the one its
/// report says it kept, or for work in place what its launch's cover audit remembers.
pub(super) async fn reopen_left_safe_house(
    state: &DaemonState,
    mission: &Mission,
    manifest: Option<&LaunchManifest>,
) -> Result<Option<SafeHouse>, ApiErrorResponse> {
    let Some(operation_id) = &mission.operation_id else {
        return Ok(None);
    };
    let configured = state.roster.operation(operation_id);
    let reopen = match (&mission.safe_house, &configured) {
        (Some(report), _) if report.kept => Some((report.clone(), true)),
        // Work in place has no report; the cover audit remembers where it began.
        (_, Ok(configured)) if !configured.workspace.isolate => manifest.and_then(|manifest| {
            manifest.cover.as_ref().map(|audit| {
                (
                    SafeHouseReport {
                        path: manifest.working_directory.clone(),
                        branch: None,
                        base: Some(audit.base.clone()).filter(|base| !base.is_empty()),
                        kept: true,
                        changes: Vec::new(),
                    },
                    false,
                )
            })
        }),
        _ => None,
    };
    let Some((report, isolate)) = reopen else {
        return Ok(None);
    };
    let configured = configured.map_err(configuration_error)?.clone();
    let plugins = state.plugins.clone();
    let name = mission
        .handle
        .clone()
        .unwrap_or_else(|| mission.mission_id.to_string());
    let title = mission.prompt.clone();
    let state_dir = state.station.state_dir().map_err(runtime_error)?;
    tokio::task::spawn_blocking(move || {
        open_safe_house(
            &plugins,
            &configured,
            &name,
            &title,
            Some(&state_dir),
            isolate,
            Some(report),
            None,
        )
    })
    .await
    .map_err(|error| runtime_error(format!("safe-house recovery worker failed: {error}")))?
    .map_err(configuration_error)
}

/// Finishes the safe house a Mission with no live Run left waiting (one that stalled, or
/// whose turn ended while it waited), now that the Mission has ended. What goes wrong is logged:
/// the Mission has ended either way, and its house stays where its report says.
async fn finish_left_safe_house(state: &DaemonState, mission_id: &str) {
    let Some(mission) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned())
    else {
        return;
    };
    let (Some(report), Some(operation_id)) = (
        mission.safe_house.clone().filter(|report| report.kept),
        mission.operation_id.clone(),
    ) else {
        return;
    };
    let Ok(configured) = state.roster.operation(&operation_id).cloned() else {
        return;
    };
    let (plugins, state_dir) = (state.plugins.clone(), state.station.state_dir().ok());
    let finished = tokio::task::spawn_blocking(move || {
        open_safe_house(
            &plugins,
            &configured,
            mission
                .handle
                .as_deref()
                .unwrap_or(mission.mission_id.as_str()),
            &mission.prompt,
            state_dir.as_deref(),
            true,
            Some(report),
            None,
        )?
        .map(|house| house.finish().map_err(|error| error.to_string()))
        .transpose()
    })
    .await;
    match finished {
        Ok(Ok(Some(report))) => {
            if let Ok(mut missions) = state.missions.lock() {
                let _ = missions.set_safe_house(mission_id, report);
            }
        }
        Ok(Ok(None)) => {}
        Ok(Err(error)) => {
            tracing::warn!(%error, "Mission {mission_id:?}: its safe house was not finished");
        }
        Err(error) => {
            tracing::warn!(%error, "Mission {mission_id:?}: its safe house was not finished");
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

    #[test]
    fn a_failed_cover_policy_marks_the_mission_blown() {
        let event = AgentEvent {
            kind: "completed".to_owned(),
            text: None,
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        };
        let finished = FinishOutcome {
            cover_blown: true,
            fail_on_blow: true,
            failure: None,
            #[cfg(feature = "publisher")]
            telemetry: None,
        };

        let event = apply_finish_outcome(event, &finished);

        assert_eq!(event.kind, "blown");
        assert_eq!(event.text.as_deref(), Some("cover blown"));
    }

    #[test]
    fn a_flagged_cover_preserves_the_agent_outcome() {
        let event = AgentEvent {
            kind: "completed".to_owned(),
            text: None,
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        };
        let finished = FinishOutcome {
            cover_blown: true,
            fail_on_blow: false,
            failure: None,
            #[cfg(feature = "publisher")]
            telemetry: None,
        };

        let event = apply_finish_outcome(event, &finished);

        assert_eq!(event.kind, "completed");
    }

    #[test]
    fn finishing_a_mission_without_history_records_cover_as_not_checkable() {
        let run_id = RunId::try_new("run-plain").unwrap();
        let mission_id = MissionId::try_new("mission-plain").unwrap();
        let mut missions = MissionStore::default();
        missions
            .create(
                mission_id.clone(),
                None,
                "work in a copy".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        missions
            .transition(mission_id.as_str(), MissionState::Working)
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
        let spec = SafeHouseSpec {
            operation_id: "G".to_owned(),
            mission_id: mission_id.to_string(),
            title: "work in a copy".to_owned(),
            source: ".".to_owned(),
            base: "HEAD".to_owned(),
            branch: "{id}".to_owned(),
            isolate: false,
            state_root: ".".to_owned(),
            reopen: None,
            checkpoint: None,
            trial: None,
            clone: None,
            repository: None,
            allow_rewritten_base: false,
        };
        let house = SafeHouse::open(&MockPlainProvider, &spec).unwrap();
        state.runs.lock().unwrap().insert(
            mission_id.to_string(),
            AgentOperation {
                handler_provider: "mock-agent".to_owned(),
                terminal_provider: "mock-terminal".to_owned(),
                working_directory: ".".to_owned(),
                environment: BTreeMap::new(),
                model: None,
                effort: None,
                cover: Some(CoverAudit {
                    policy: "covert".to_owned(),
                    base: String::new(),
                    identity: None,
                    fail_on_blow: true,
                }),
                safe_house: Some(house),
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

        let outcome = finish_operation(&state, mission_id.as_str(), &run, None).unwrap();

        assert!(outcome.failure.is_none() && !outcome.cover_blown);
        let report = state
            .missions
            .lock()
            .unwrap()
            .get(mission_id.as_str())
            .unwrap()
            .cover
            .clone()
            .expect("a cover report is recorded");
        assert!(!report.checkable, "no history is not a pass");
        assert!(!report.blown && report.commits == 0 && report.violations.is_empty());
    }

    #[tokio::test]
    async fn a_handler_is_given_the_clearance_the_agent_works_at_when_it_starts_and_resumes() {
        use crate::directorates::registry::clearance::ClearanceGrant;
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n",
        );
        let mission = format!("clearance-at-launch-{}", std::process::id());
        let other = format!("clearance-at-start-{}", std::process::id());
        for id in [&mission, &other] {
            state
                .missions
                .lock()
                .unwrap()
                .create(
                    MissionId::try_new(id).unwrap(),
                    Some("G".to_owned()),
                    "work".to_owned(),
                    Some("007".to_owned()),
                    None,
                )
                .unwrap();
        }
        let start = |id: String| {
            let state = state.clone();
            async move {
                let _ = start_mission(
                    State(state),
                    axum::extract::Path(id),
                    Json(StartMission {
                        working_directory: None,
                        initial_context: Vec::new(),
                        environment: BTreeMap::new(),
                    }),
                )
                .await
                .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
            }
        };
        let resume = |id: String| {
            let state = state.clone();
            async move {
                let _ = resume_mission(
                    State(state),
                    axum::extract::Path(id),
                    Json(ResumeMission {
                        message: Some("carry on".to_owned()),
                        environment: BTreeMap::new(),
                    }),
                )
                .await
                .unwrap_or_else(|error| panic!("resume failed: {:?}", error.1.0.error));
            }
        };
        let started_at = |id: &str| {
            RECORDED_STARTS
                .lock()
                .unwrap()
                .iter()
                .find(|request| request.mission_id.as_str() == id)
                .expect("the handler was started")
                .clearance
                .clone()
        };
        let resumed_at = |id: &str| {
            RECORDED_RESUMES
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|request| request.mission_id.as_str() == id)
                .expect("the handler was resumed")
                .clearance
                .clone()
        };

        start(mission.clone()).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;
        assert_eq!(started_at(&mission), "field");
        resume(mission.clone()).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;
        assert_eq!(resumed_at(&mission), "field");

        // Lowered between launches: the next resume and the next start carry it.
        let now = state.clock.now() as f64;
        state
            .intake
            .put_clearance_grant(&ClearanceGrant::lower("007", "G", "desk", "ops", now))
            .unwrap();
        resume(mission.clone()).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;
        assert_eq!(resumed_at(&mission), "desk");
        start(other.clone()).await;
        wait_for_state(&state, &other, MissionState::Blocked).await;
        assert_eq!(started_at(&other), "desk");

        // Removed: a resume takes the configured clearance back.
        state.intake.remove_clearance_grant("G", "007").unwrap();
        resume(mission.clone()).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;
        assert_eq!(resumed_at(&mission), "field");

        for id in [&mission, &other] {
            finalize_mission_resources(&state, id, true, false)
                .await
                .unwrap_or_else(|error| panic!("finalize failed: {:?}", error.1.0.error));
        }
        state.stopping.store(true, Ordering::Release);
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_run_gets_its_leased_credentials_and_a_green_ink_one_only_with_an_approval() {
        let root = tempfile::tempdir().unwrap();
        let theater_root = tempfile::tempdir().unwrap();
        fs::create_dir_all(theater_root.path().join("work")).unwrap();
        let (mut state, _) = remote_hands_state(root.path(), theater_root.path(), phone());
        let mission_id = format!("credentials-{}", std::process::id());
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
        let recorded = |starts: bool| {
            if starts {
                RECORDED_STARTS
                    .lock()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|request| request.mission_id.as_str() == mission_id)
                    .map(|request| request.environment.clone())
            } else {
                RECORDED_RESUMES
                    .lock()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|request| request.mission_id.as_str() == mission_id)
                    .map(|request| request.environment.clone())
            }
            .expect("the handler was called")
        };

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
        let environment = recorded(true);
        assert_eq!(environment["FORGE_TOKEN"], "fake-forge-token-0451");
        assert!(
            !environment.contains_key("RELEASE_TOKEN"),
            "a green ink credential waits for its approval"
        );
        for place in [root.path(), theater_root.path()] {
            assert!(
                files_holding(place, "fake-forge-token").is_empty(),
                "no lease value is written on the Station or the Theater"
            );
        }
        let leased: Vec<_> = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "credential")
            .collect();
        assert_eq!(leased.len(), 1);
        assert_eq!(leased[0].detail[TimelineDetailKey::Secrets], "forge-token");

        // An approval of another kind does not unlock it; a release approval does, once.
        let now = state.clock.now() as f64;
        let run = RunId::try_new("provider-id-remote").unwrap();
        let file_and_approve = |kind: &str, target: &str, until: f64| {
            let request = crate::directorates::registry::approvals::ApprovalRequest::try_new(
                "G",
                MissionId::try_new(&mission_id).unwrap(),
                run.clone(),
                "007",
                crate::ActionScope::try_new(kind, target).unwrap(),
                "ship it",
                kind,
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
                    &crate::Ruling::approve("operator", 1, now, until),
                )
                .unwrap();
            request
        };
        file_and_approve("push", "origin:refs/heads/main", now + 600.0);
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
            }
        };
        resume(state.clone()).await;
        assert!(!recorded(false).contains_key("RELEASE_TOKEN"));

        // An approval that lasts for ages still leases for at most an hour.
        let release = file_and_approve("release", "tag v1.0.0", 1.0e300);
        resume(state.clone()).await;
        let environment = recorded(false);
        assert_eq!(environment["RELEASE_TOKEN"], "fake-release-token-0451");
        assert_eq!(environment["FORGE_TOKEN"], "fake-forge-token-0451");
        let leased = state.intake.timeline_events("G").unwrap();
        assert!(leased.iter().any(|event| {
            event.kind == "credential"
                && event.detail.get(TimelineDetailKey::Approval) == Some(&release.id)
                && event.detail[TimelineDetailKey::Secrets] == "forge-token,release-token"
        }));

        // Single use: the same approval does not lease it again.
        resume(state.clone()).await;
        assert!(!recorded(false).contains_key("RELEASE_TOKEN"));

        // Ending the Mission revokes what is still leased.
        let before = revoked_for(&mission_id);
        finalize_mission_resources(&state, &mission_id, true, false)
            .await
            .unwrap_or_else(|error| panic!("finalize failed: {:?}", error.1.0.error));
        assert_eq!(revoked_for(&mission_id), before + 1);
        assert!(state.station.credentials.issued_for(&mission_id).is_empty());
        for place in [root.path(), theater_root.path()] {
            assert!(files_holding(place, "fake-release-token").is_empty());
        }
        state.stopping.store(true, Ordering::Release);
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_mission_runs_in_a_theater_made_for_it_which_is_gone_once_the_mission_is_done() {
        use crate::directorates::m::theaters::{AgentMode, EphemeralAccess};
        let root = tempfile::tempdir().unwrap();
        let made_root = tempfile::tempdir().unwrap();
        let mut state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-recorder\"\n",
        );
        fs::write(
            root.path().join("operations.toml"),
            "[operation.G]\ntheater = \"scratch\"\n",
        )
        .unwrap();
        state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());
        let template = Theater::new(
            "scratch",
            TheaterAccess::Ephemeral(
                EphemeralAccess::new("mock-maker")
                    .setting("root", made_root.path().to_string_lossy().into_owned())
                    .keeping_failed(1, 24),
            ),
        )
        .agents(AgentMode::RemoteHands)
        .workdir("/work");
        let mut theaters = Theaters::default();
        theaters.insert(template).unwrap();
        state.transports = Arc::new(Transports::build(&theaters, &state.plugins));
        let missions: Vec<String> = ["done", "failed-1", "failed-2"]
            .iter()
            .map(|name| format!("ephemeral-{name}-{}", std::process::id()))
            .collect();
        for mission in &missions {
            state
                .missions
                .lock()
                .unwrap()
                .create(
                    MissionId::try_new(mission).unwrap(),
                    Some("G".to_owned()),
                    "work in a clean Theater".to_owned(),
                    Some("007".to_owned()),
                    None,
                )
                .unwrap();
        }
        let run = |state: DaemonState, mission: String, end: MissionState| async move {
            let _ = start_mission(
                State(state.clone()),
                axum::extract::Path(mission.clone()),
                Json(StartMission {
                    working_directory: None,
                    initial_context: Vec::new(),
                    environment: BTreeMap::new(),
                }),
            )
            .await
            .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
            wait_for_state(&state, &mission, MissionState::Blocked).await;
            let theater = state
                .missions
                .lock()
                .unwrap()
                .operation(&mission)
                .and_then(|manifest| manifest.theater_id)
                .unwrap();
            let environment = RECORDED_STARTS
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|request| request.mission_id.as_str() == mission)
                .map(|request| request.environment.clone())
                .unwrap();
            let (failed, written) = call_theater_tool(
                &environment,
                "fs_write",
                serde_json::json!({"path": "hello.txt", "content": "made for one Mission\n"}),
            )
            .await;
            assert!(!failed, "{written}");
            finalize_mission_resources(&state, &mission, true, false)
                .await
                .unwrap_or_else(|error| panic!("finalize failed: {:?}", error.1.0.error));
            let mut book = state.missions.lock().unwrap();
            if end == MissionState::Done {
                book.transition(&mission, MissionState::Working).unwrap();
            }
            book.transition(&mission, end).unwrap();
            theater
        };

        // The first Mission gets a Theater of its own, and its work lands there.
        let first = run(state.clone(), missions[0].clone(), MissionState::Done).await;
        assert_eq!(first, format!("scratch-{}", missions[0]));
        assert_eq!(
            crate::station::transports::testing::memory_of(&made_root.path().join(&first))
                .file("/work/hello.txt")
                .as_deref(),
            Some(b"made for one Mission\n".as_slice())
        );
        let made = state.transports.summary(&first, true).unwrap();
        assert_eq!(made.made_for.as_deref(), Some(missions[0].as_str()));
        assert!(!root.path().join("checkout/hello.txt").exists());

        // Done: the next sweep destroys it.
        ephemeral::sweep(&state);
        assert!(
            !made_root.path().join(&first).exists(),
            "the Theater is gone"
        );
        assert!(state.transports.theater(&first).is_none());

        // Failed Missions' Theaters are kept for inspection, at most one here: the newest.
        let older = run(state.clone(), missions[1].clone(), MissionState::Failed).await;
        let newer = run(state.clone(), missions[2].clone(), MissionState::Failed).await;
        ephemeral::sweep(&state);
        assert!(!made_root.path().join(&older).exists());
        assert!(made_root.path().join(&newer).exists());
        assert!(
            crate::station::transports::testing::memory_of(&made_root.path().join(&newer))
                .file("/work/hello.txt")
                .is_some(),
            "what a kept Theater's Mission wrote is still there"
        );

        // A Station that restarts adopts what the provider still lists.
        state.transports = Arc::new(Transports::build(&theaters, &state.plugins));
        assert!(state.transports.theater(&newer).is_none());
        ephemeral::sweep(&state);
        let adopted = state.transports.summary(&newer, true).unwrap();
        assert_eq!(adopted.made_for.as_deref(), Some(missions[2].as_str()));
        assert!(
            made_root.path().join(&newer).exists(),
            "a kept Theater stays"
        );
        state.stopping.store(true, Ordering::Release);
    }
}
