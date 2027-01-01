//! The loop that turns a harness's events into the Mission's state, and what it does on a refusal, a kill or a rerun.

use super::*;

pub(super) fn spawn_event_pump(
    state: DaemonState,
    mission_id: String,
    run: Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    let monitor = state
        .runs
        .lock()
        .ok()
        .and_then(|runs| {
            runs.get(&mission_id)
                .map(|operation| operation.watchdog.clone())
        })
        .unwrap_or_default();
    spawn_event_pump_with_monitor(state, mission_id, run, monitor);
}

pub(super) fn spawn_event_pump_with_monitor(
    state: DaemonState,
    mission_id: String,
    run: Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    monitor: Watchdog,
) {
    if let Ok(mut runs) = state.runs.lock()
        && let Some(operation) = runs.get_mut(&mission_id)
        && Arc::ptr_eq(&operation.run, &run)
    {
        operation.watchdog = monitor.clone();
    }
    let event_pumps = state.event_pumps.clone();
    let runtime = tokio::runtime::Handle::current();
    let event_pump = tokio::task::spawn_blocking(move || {
        let attached = attach::MissionRoom::open(&state, &mission_id, runtime);
        let mut output_revision = monitor.output_revision();
        let mut usage_tracker = UsageTracker::default();
        let mut budget_notices = BTreeSet::new();
        let trial = state
            .missions
            .lock()
            .ok()
            .and_then(|missions| missions.get(&mission_id)?.trial.clone());
        let mut trial_meter = trials::Meter::default();
        let trial_started = Instant::now();
        let (exposure, gate, reach) = state
            .runs
            .lock()
            .ok()
            .and_then(|runs| {
                runs.get(&mission_id).map(|operation| {
                    (
                        operation.exposure.clone(),
                        operation.gate.clone(),
                        operation.reach.clone(),
                    )
                })
            })
            .unwrap_or_default();
        let mut announced = exposure.exposures().len();
        medical::persist_exposure(&state, &mission_id, &exposure.exposures());
        let mut notes = recovery::Notes::new(&state.intake.limits().runs);
        let mut tape = contexts::EventTape::new(state.intake.limits().contexts.context_bytes);
        let mut last_run: Option<RunId> = None;
        let launched = Launched::of(&state, &mission_id);
        let mut words = last_words::LastWords::new(state.intake.limits().runs.final_report_bytes);
        // The first time the conversation fills its model's window it is shortened in this
        // session and the work goes on; the second time the Mission starts a fresh Run.
        let mut window_retried = false;
        loop {
            medical::sync_exposure(&state, &mission_id, &exposure, &mut announced);
            if state.stopping.load(Ordering::Acquire) {
                stop_operation(&state, &mission_id, &run);
                break;
            }
            if !is_current_run(&state, &mission_id, &run) {
                break;
            }
            if trial.as_ref().is_some_and(|trial| {
                trial_started.elapsed() >= Duration::from_secs(trial.budget.seconds.get())
            }) {
                finish_trial_budget(&state, &mission_id, &run);
                break;
            }
            preflight::tick(&state, &mission_id, &run);
            gate.yield_to_operator();
            let result = (|| {
                let run = run.lock().map_err(|_| "Run lock was poisoned".to_owned())?;
                let event = run.next_event(1_000).map_err(|error| error.to_string())?;
                let run_id = provider_id(run.session_id()).map_err(|error| error.to_string())?;
                Ok::<_, String>((event, run_id))
            })();
            if !is_current_run(&state, &mission_id, &run) {
                break;
            }
            if let Ok((_, Some(reported))) = &result
                && resumed_another_run(&state, &mission_id, reported)
            {
                refuse_resumed_run(&state, &mission_id, &run);
                break;
            }
            match result {
                Ok((Some(event), run_id)) => {
                    if trial.is_none()
                        && !window_retried
                        && fills_the_window(&event)
                        && shorten_for_window(&state, &mission_id, &run, &mut usage_tracker, &notes)
                    {
                        window_retried = true;
                        continue;
                    }
                    let event = if fills_the_window(&event)
                        && (trial.is_some() || !can_compact(&state, &mission_id))
                    {
                        failed_for_the_window(event)
                    } else {
                        event
                    };
                    monitor.record_event(&event);
                    attached.room.publish_event(&event);
                    tape.record(&event);
                    let closing = words.follow(&event);
                    state.ledgers.event(
                        &state,
                        &mission_id,
                        (
                            run_id.as_ref().or(last_run.as_ref()).map(RunId::as_str),
                            launched.as_ref().map(|launched| &launched.environment),
                        ),
                        &event,
                    );
                    if run_id.is_some() {
                        last_run.clone_from(&run_id);
                    }
                    attach_observed_run(&state, &mission_id, &run, run_id);
                    notes.record(&event);
                    notes.write_if_due(&state, &mission_id);
                    medical::expose_by_tools(&state, &exposure, &event);
                    accounts::observe_quota(
                        &state,
                        &mission_id,
                        crate::directorates::medical::usage::buckets_of(&event),
                    );
                    medical::sync_exposure(&state, &mission_id, &exposure, &mut announced);
                    let trial_stopped = trial
                        .as_ref()
                        .is_some_and(|trial| trial_meter.observe(trial.budget, &event));
                    let recorded = crate::directorates::medical::usage::spend_of(&event).and_then(
                        |reported| {
                            medical::record_usage(&state, &mission_id, &mut usage_tracker, reported)
                        },
                    );
                    // What the deciding turn spends counts as the Run's, and is bounded.
                    if let Some(recorded) = &recorded {
                        preflight::note_spend(&state, &mission_id, &run, recorded.run.tokens());
                    }
                    if let Some(recorded) = recorded
                        && medical::enforce_budget(
                            &state,
                            &mission_id,
                            &recorded,
                            &mut budget_notices,
                        )
                        .is_some()
                        && !matches!(
                            event.kind.as_str(),
                            "completed" | "failed" | LIMIT_EVENT | CANCELLED_EVENT
                        )
                    {
                        queue_event(&state, &mission_id, event);
                        if trial.is_some() {
                            finish_trial_budget(&state, &mission_id, &run);
                        } else {
                            medical::stop_for_budget(&state, &mission_id, &run);
                        }
                        break;
                    }
                    if trial_stopped {
                        queue_event(&state, &mission_id, event);
                        finish_trial_budget(&state, &mission_id, &run);
                        break;
                    }
                    // The writes above take time, in which a resume can replace this Run; what
                    // its harness says from here on would be taken for the Mission's.
                    if !is_current_run(&state, &mission_id, &run) {
                        break;
                    }
                    if trial.is_none() && fills_the_window(&event) {
                        handle_full_window(&state, &mission_id, &run, event);
                        break;
                    }
                    if trial.is_none() && event.kind == LIMIT_EVENT {
                        handle_limit(&state, &mission_id, &run, event);
                        break;
                    }
                    loadout_run::note_server_event(&state, &mission_id, &event);
                    if event.kind == DENIED_EVENT {
                        note_denied_tools(&state, &mission_id, &event);
                    }
                    if matches!(
                        event.kind.as_str(),
                        "completed" | "failed" | CANCELLED_EVENT
                    ) && end_interrupted_turn(&state, &mission_id, &run)
                    {
                        queue_event(
                            &state,
                            &mission_id,
                            AgentEvent {
                                kind: "blocked".to_owned(),
                                text: Some("the interrupted turn ended".to_owned()),
                                data: None,
                                limit: None,
                                tools: Vec::new(),
                                report: event.report.clone(),
                            },
                        );
                        break;
                    }
                    #[cfg(feature = "cables-mcp")]
                    if event.kind == "completed"
                        && green_ink::end_turn_waiting(&state, &mission_id, &run)
                    {
                        queue_event(&state, &mission_id, event);
                        break;
                    }
                    // The end of the turn that asked whether the work is already there: when it
                    // is not, the Run goes on with the brief; when it is, the Mission finishes as
                    // any does, and what it shows for review and verification is the evidence.
                    if trial.is_none()
                        && preflight::ends_turn(&event)
                        && preflight::turn_ended(&state, &mission_id, &run)
                    {
                        break;
                    }
                    let event = if trial.is_none() {
                        preflight::reported(&state, &mission_id, event)
                    } else {
                        event
                    };
                    if event.kind == "completed" {
                        let said = event.text.as_ref().filter(|text| !text.trim().is_empty());
                        let closing = said.cloned().or(closing);
                        let closing = closing.as_deref();
                        verdicts::file_final_report(&state, &mission_id, closing);
                        vetting::review_completed(&state, &mission_id, closing);
                        review::reviewer_answered(&state, &mission_id, closing);
                        if trial.is_none()
                            && (review::holds_plan(&state, &mission_id, &run, closing)
                                || review::holds_output(&state, &mission_id, &run, closing))
                        {
                            break;
                        }
                    }
                    if matches!(event.kind.as_str(), "completed" | "failed")
                        || (trial.is_some() && event.kind == LIMIT_EVENT)
                    {
                        let mut event = event;
                        if event.kind == LIMIT_EVENT {
                            event.kind = "failed".to_owned();
                        }
                        // A harness a signal ended while this Station asked for nothing is a lost Run: its
                        // brief is queued again as a new run, not filed failed.
                        if trial.is_none()
                            && event.kind == "failed"
                            && let Some((reason, end)) = killed_from_outside(
                                &state,
                                &mission_id,
                                &run,
                                event.text.as_deref(),
                            )
                        {
                            notes.write_now(&state, &mission_id);
                            lose_killed(&state, &mission_id, &run, &reason, end);
                            break;
                        }
                        let grader = trial
                            .as_ref()
                            .filter(|_| event.kind == "completed")
                            .map(|trial| &trial.grader);
                        let finished = finish_operation(&state, &mission_id, &run, grader);
                        let event = with_login_note(&state, &mission_id, event);
                        publish_finished_event(&state, &mission_id, event, finished);
                        break;
                    }
                    apply_event_state(&state, &mission_id, &event);
                    queue_event(&state, &mission_id, event);
                }
                Ok((None, run_id)) => {
                    state.ledgers.flush(&state, &mission_id, false);
                    attach_observed_run(&state, &mission_id, &run, run_id);
                    notes.write_if_due(&state, &mission_id);
                    if let Some(reason) = reach.lost() {
                        notes.write_now(&state, &mission_id);
                        recovery::give_up_with(
                            &state,
                            &mission_id,
                            Some(&run),
                            &reason,
                            RunEnd::new(RunEndKind::StationGone),
                        );
                        break;
                    }
                }
                // A harness given up as lost is retried, not failed, whatever its reader said.
                Err(_) if reach.lost().is_some() => {
                    let reason = reach.lost().unwrap_or_default();
                    notes.write_now(&state, &mission_id);
                    recovery::give_up_with(
                        &state,
                        &mission_id,
                        Some(&run),
                        &reason,
                        RunEnd::new(RunEndKind::StationGone),
                    );
                    break;
                }
                Err(error) => {
                    if trial.is_none()
                        && let Some((reason, end)) =
                            killed_from_outside(&state, &mission_id, &run, Some(&error))
                    {
                        notes.write_now(&state, &mission_id);
                        lose_killed(&state, &mission_id, &run, &reason, end);
                        break;
                    }
                    let event = AgentEvent {
                        kind: "failed".to_owned(),
                        text: Some(error),
                        data: None,
                        limit: None,
                        tools: Vec::new(),
                        report: None,
                    };
                    let finished = finish_operation(&state, &mission_id, &run, None);
                    let event = with_login_note(&state, &mission_id, event);
                    publish_finished_event(&state, &mission_id, event, finished);
                    break;
                }
            }

            if !is_current_run(&state, &mission_id, &run) {
                break;
            }
            let current_output_revision = monitor.output_revision();
            if current_output_revision != output_revision {
                output_revision = current_output_revision;
                // Output does not end a wait for green ink, an answer or an operator's resume:
                // the end of an interrupted turn is output too.
                let resumed = state.missions.lock().ok().and_then(|mut missions| {
                    let mission = missions.get(&mission_id)?;
                    (mission.state == MissionState::Blocked
                        && !matches!(
                            mission.blocked_reason.as_deref(),
                            Some(
                                GREEN_INK_REASON
                                    | crate::station::issues::ISSUE_REASON
                                    | INTERRUPTED_REASON
                            )
                        ))
                    .then(|| missions.transition(&mission_id, MissionState::Working).ok())
                    .flatten()
                });
                if resumed.is_some() {
                    publish_lifecycle(&state, &mission_id, MissionState::Working);
                    queue_event(
                        &state,
                        &mission_id,
                        AgentEvent {
                            kind: "working".to_owned(),
                            text: Some("terminal output resumed".to_owned()),
                            data: None,
                            limit: None,
                            tools: Vec::new(),
                            report: None,
                        },
                    );
                }
            }

            if monitor.is_waiting_at_prompt()
                && state
                    .missions
                    .lock()
                    .ok()
                    .and_then(|missions| missions.get(&mission_id).map(|mission| mission.state))
                    == Some(MissionState::Working)
            {
                let event = AgentEvent {
                    kind: "blocked".to_owned(),
                    text: Some("waiting at a terminal prompt".to_owned()),
                    data: None,
                    limit: None,
                    tools: Vec::new(),
                    report: None,
                };
                apply_event_state(&state, &mission_id, &event);
                queue_event(&state, &mission_id, event);
            }

            #[cfg(feature = "cables-mcp")]
            if state.runs.lock().is_ok_and(|runs| {
                runs.get(&mission_id)
                    .and_then(|operation| operation.cables_mcp.as_ref())
                    .is_some_and(cables_mcp::Endpoint::is_waiting)
            }) {
                monitor.record_activity();
            }
            let looping = monitor.is_looping();
            let max_runtime = monitor.is_max_runtime_exceeded();
            if max_runtime || looping || monitor.is_stalled() {
                let reason = if max_runtime {
                    format!(
                        "maximum Run runtime of {:.1} seconds was reached",
                        monitor.max_runtime().unwrap_or_default().as_secs_f64()
                    )
                } else if looping {
                    format!(
                        "no new terminal line for {:.1} seconds after repeated output",
                        monitor.loop_timeout().as_secs_f64()
                    )
                } else if monitor.is_waiting_at_prompt() {
                    format!(
                        "agent waited at a terminal prompt for {:.1} seconds",
                        monitor.timeout().as_secs_f64()
                    )
                } else {
                    format!(
                        "no new output for {:.1} seconds",
                        monitor.timeout().as_secs_f64()
                    )
                };
                let event = AgentEvent {
                    kind: "stalled".to_owned(),
                    text: Some(reason),
                    data: None,
                    limit: None,
                    tools: Vec::new(),
                    report: None,
                };
                gate.close();
                apply_event_state(&state, &mission_id, &event);
                queue_event(&state, &mission_id, event);
                if let Ok(run) = run.lock() {
                    let _ = run.interrupt();
                }
                // Not an end: the safe house stays for the resume or retry that goes on from here.
                stop_run_keeping_mission(&state, &mission_id, &run);
                if !max_runtime {
                    let kind = if looping {
                        IncidentKind::Loop
                    } else {
                        IncidentKind::Stall
                    };
                    medical::report_incident(&state, &mission_id, kind);
                }
                break;
            }
        }
        state.ledgers.close(&state, &mission_id);
        if let (Some(launched), Some(run_id)) = (launched, last_run) {
            launched.file_context(&state, &mission_id, run_id.as_str(), &tape);
        }
    });
    if let Ok(mut event_pumps) = event_pumps.lock() {
        event_pumps.retain(|event_pump| !event_pump.is_finished());
        event_pumps.push(event_pump);
    }
}

/// How a Mission's harness was launched, for asking its handler where it keeps the Run.
struct Launched {
    handler: String,
    working_directory: String,
    environment: BTreeMap<String, String>,
    /// A runner on another host supervises it: its record is there, not here.
    remote: bool,
}

impl Launched {
    fn of(state: &DaemonState, mission_id: &str) -> Option<Self> {
        let runs = state.runs.lock().ok()?;
        let operation = runs.get(mission_id)?;
        Some(Self {
            handler: operation.handler_provider.clone(),
            working_directory: operation.working_directory.clone(),
            environment: operation.environment.clone(),
            remote: operation.runner.is_some(),
        })
    }

    /// Files the context of `run_id`, which ran Mission `mission_id`: its harness's record,
    /// asked of the handler built with its defaults, or the events in `tape`.
    fn file_context(
        self,
        state: &DaemonState,
        mission_id: &str,
        run_id: &str,
        tape: &contexts::EventTape,
    ) {
        let operation = state.missions.lock().ok().and_then(|missions| {
            missions
                .get(mission_id)
                .and_then(|m| m.operation_id.clone())
        });
        let Some(operation) = operation else {
            return;
        };
        let record = if self.remote {
            None
        } else {
            state
                .plugins
                .handler(&self.handler, None)
                .ok()
                .and_then(|handler| {
                    handler
                        .run_record(RunRecordQuery {
                            run_id: run_id.to_owned(),
                            working_directory: self.working_directory,
                            environment: self.environment,
                        })
                        .ok()
                        .flatten()
                })
        };
        contexts::file(
            state,
            ContextOwner::Mission {
                operation,
                mission: mission_id.to_owned(),
            },
            run_id,
            &self.handler,
            record,
            tape,
        );
    }
}

/// The reason and end of a Run whose harness a signal ended while its Mission was working and this
/// Station asked for nothing (a stop or an interrupt takes the Run out of the Station's book
/// first): the harness was killed from outside, so the Run is lost and its work goes on as a new
/// run, never a failure of the Mission's own.
fn killed_from_outside(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    text: Option<&str>,
) -> Option<(String, RunEnd)> {
    let reason = text?;
    let end = RunEnd::from_reason(reason, RunEndKind::Unknown);
    let working = state
        .missions
        .lock()
        .ok()?
        .get(mission_id)
        .is_some_and(|mission| mission.state == MissionState::Working);
    (end.by == RunEndKind::Signal && working && is_current_run(state, mission_id, run))
        .then(|| (reason.to_owned(), end))
}

/// Gives up a Run that was [`killed_from_outside`]. A service manager that stops this Station ends
/// its harnesses with the same signal, so while the Station stops the Run is stopped as the Station
/// stops the others: its Mission waits here for the next start.
fn lose_killed(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    reason: &str,
    end: RunEnd,
) {
    if state.stopping.load(Ordering::Acquire) {
        stop_operation(state, mission_id, run);
    } else {
        recovery::give_up_with(state, mission_id, Some(run), reason, end);
    }
}

fn is_current_run(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) -> bool {
    state
        .runs
        .lock()
        .ok()
        .and_then(|runs| {
            runs.get(mission_id)
                .map(|operation| Arc::ptr_eq(&operation.run, run))
        })
        .unwrap_or(false)
}

/// Whether the live Run of `mission_id` was resumed on another Run than `reported`.
fn resumed_another_run(state: &DaemonState, mission_id: &str, reported: &RunId) -> bool {
    state.runs.lock().is_ok_and(|runs| {
        runs.get(mission_id).is_some_and(|operation| {
            operation.resumed
                && operation
                    .run_id
                    .as_ref()
                    .is_some_and(|expected| another_run(Some(reported), expected))
        })
    })
}

/// Stops a harness that resumed another Run than it was asked for. The Mission gets no final
/// state from it and records nothing of that Run: it waits, blocked, for another resume.
fn refuse_resumed_run(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    tracing::info!("Mission {mission_id:?}: {RESUME_NOT_RETAINED}; the resume is refused");
    stop_run_keeping_mission(state, mission_id, run);
    let blocked = state.missions.lock().is_ok_and(|mut missions| {
        missions
            .block_for(mission_id, RESUME_REFUSED_REASON)
            .is_ok()
    });
    if blocked {
        sync_run_record(state, mission_id);
        publish_lifecycle(state, mission_id, MissionState::Blocked);
    }
    queue_event(
        state,
        mission_id,
        AgentEvent {
            kind: "blocked".to_owned(),
            text: Some(RESUME_NOT_RETAINED.to_owned()),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        },
    );
}

/// Stops a harness launched at more than its Agent's clearance now shows, and leaves the Mission
/// waiting: a resume launches it again at what the Agent works at then.
pub(super) fn stop_for_clearance(
    state: &DaemonState,
    mission_id: &str,
    operation: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    launched: &str,
    now: &str,
) {
    let text = format!(
        "the Agent's clearance fell from {launched} to {now}, so its harness was stopped; resuming \
         the Mission goes on at {now}"
    );
    tracing::info!("Mission {mission_id:?}: {text}");
    #[cfg(feature = "publisher")]
    let telemetry = state
        .runs
        .lock()
        .ok()
        .and_then(|runs| runs.get(mission_id)?.telemetry.clone());
    if let Ok(run) = run.lock() {
        let _ = run.interrupt();
    }
    stop_run_keeping_mission(state, mission_id, run);
    let blocked = state
        .missions
        .lock()
        .is_ok_and(|mut missions| missions.block_for(mission_id, CLEARANCE_REASON).is_ok());
    if blocked {
        sync_run_record(state, mission_id);
        #[cfg(feature = "publisher")]
        if let Some(telemetry) = &telemetry {
            telemetry.publish_lifecycle_for("blocked", Some(CLEARANCE_REASON));
        }
    }
    let record = crate::directorates::registry::store::AuditRecord {
        id: format!("agent.clearance.stop-{}", uuid::Uuid::new_v4().simple()),
        actor: format!("station:{}", state.station_id),
        action: "agent.clearance.stop".to_owned(),
        operation: operation.to_owned(),
        resource: None,
        target: format!("{mission_id}:{launched}:{now}"),
        at: state.clock.now() as f64,
    };
    if let Err(error) = state.intake.record_audit(&record) {
        tracing::error!(%error, "clearance stop audit record was not written");
    }
    queue_event(
        state,
        mission_id,
        AgentEvent {
            kind: "blocked".to_owned(),
            text: Some(text),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        },
    );
}

/// Stops a Run whose Mission goes on waiting: its harness is closed and its credentials
/// released, while the Mission's state and safe house stay for the resume that continues it.
pub(super) fn stop_run_keeping_mission(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    let operation = state.runs.lock().ok().and_then(|mut runs| {
        runs.get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, run))
            .then(|| runs.remove(mission_id))
            .flatten()
            .inspect(|operation| operation.gate.close())
    });
    let Some(operation) = operation else {
        return;
    };
    credentials::release(state, mission_id);
    if let Ok(run) = operation.run.lock() {
        let _ = run.close();
    }
}

fn attach_observed_run(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    run_id: Option<RunId>,
) {
    let Some(run_id) = run_id else {
        return;
    };
    #[cfg(feature = "cables-mcp")]
    bind_observed_endpoint(state, mission_id, run, &run_id);
    let should_attach = state
        .runs
        .lock()
        .ok()
        .and_then(|mut runs| {
            let operation = runs.get_mut(mission_id)?;
            if !Arc::ptr_eq(&operation.run, run) || operation.run_id.is_some() {
                return None;
            }
            operation.run_id = Some(run_id.clone());
            Some(())
        })
        .is_some();
    if should_attach {
        if let Ok(mut missions) = state.missions.lock() {
            let _ = missions.attach_run(mission_id, run_id.clone());
        }
        sync_run_record(state, mission_id);
    }
    #[cfg(feature = "publisher")]
    if should_attach {
        let telemetry = state
            .runs
            .lock()
            .ok()
            .and_then(|runs| runs.get(mission_id)?.telemetry.clone());
        if let Some(telemetry) = telemetry {
            telemetry.bind(run_id);
            let current = state
                .missions
                .lock()
                .ok()
                .and_then(|missions| missions.get(mission_id).map(|mission| mission.state));
            if let Some(current) = current {
                publish_lifecycle(state, mission_id, current);
            }
        }
    }
}

/// Binds a Run's Cable endpoint to the Run once its stream has reported it: a
/// harness that reports it only after reading its first message starts with an unbound endpoint,
/// and every tool that answers for the Run refuses until this. The endpoint leaves the
/// Run's entry for the Registry write, so no other Mission waits on it; a failed bind is tried
/// again on the next read.
#[cfg(feature = "cables-mcp")]
fn bind_observed_endpoint(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    run_id: &RunId,
) {
    let endpoint = state.runs.lock().ok().and_then(|mut runs| {
        let operation = runs.get_mut(mission_id)?;
        if !Arc::ptr_eq(&operation.run, run)
            || operation
                .cables_mcp
                .as_ref()
                .is_none_or(cables_mcp::Endpoint::is_bound)
        {
            return None;
        }
        operation.cables_mcp.take()
    });
    let Some(mut endpoint) = endpoint else {
        return;
    };
    if let Err(error) = endpoint.bind_run(Some(run_id)) {
        tracing::warn!(?error, "Mission {mission_id:?}: Cable Run binding failed");
    }
    if let Ok(mut runs) = state.runs.lock()
        && let Some(operation) = runs.get_mut(mission_id)
        && Arc::ptr_eq(&operation.run, run)
    {
        operation.cables_mcp = Some(endpoint);
    }
}

pub(super) fn queue_event(state: &DaemonState, mission_id: &str, event: AgentEvent) {
    if let Ok(mut events) = state.events.lock() {
        let queue = events.entry(mission_id.to_owned()).or_default();
        if !state
            .station
            .limits()
            .scheduler
            .event_queue
            .allows(queue.len() + 1)
        {
            queue.pop_front();
        }
        queue.push_back(event);
        state.event_ready.notify_waiters();
    }
}

pub(super) fn pop_event(state: &DaemonState, mission_id: &str) -> Option<AgentEvent> {
    state
        .events
        .lock()
        .ok()
        .and_then(|mut events| events.get_mut(mission_id).and_then(VecDeque::pop_front))
}

pub(super) fn apply_event_state(
    state: &DaemonState,
    mission_id: &str,
    event: &AgentEvent,
) -> Option<MissionState> {
    let mut target = match event.kind.as_str() {
        // A turn the agent gave up waits for a person, as one it was blocked in does.
        "blocked" | CANCELLED_EVENT => MissionState::Blocked,
        "stalled" => MissionState::Stalled,
        "completed" => MissionState::Done,
        "failed" => MissionState::Failed,
        "blown" => MissionState::Blown,
        verdicts::HELD_EVENT => MissionState::Held,
        verification::VERIFYING_EVENT => MissionState::Verifying,
        _ => return None,
    };
    let Ok(mut missions) = state.missions.lock() else {
        return Some(target);
    };
    let Some(current) = missions.get(mission_id).map(|mission| mission.state) else {
        return Some(target);
    };
    let mut gate_lost = None;
    if target == MissionState::Done
        && reattached_here(state, mission_id)
        && let Some(tool) = missions.get(mission_id).and_then(|mission| {
            core_refusal(&mission.denials, &state.station.limits().denials.core_tools)
        })
    {
        gate_lost = Some(format!(
            "its Run was taken up again after a Station restart and ended with {tool} refused,              so its gate may have lost the Station"
        ));
        target = MissionState::Failed;
    }
    if current != target {
        if matches!(
            target,
            MissionState::Done | MissionState::Held | MissionState::Verifying
        ) && matches!(current, MissionState::Blocked | MissionState::Stalled)
        {
            let _ = missions.transition(mission_id, MissionState::Working);
        }
        let said = (target == MissionState::Failed)
            .then_some(event.text.as_deref())
            .flatten()
            .or(gate_lost.as_deref())
            .map(|said| {
                said.chars()
                    .take(state.intake.limits().runs.recent_event_chars.or_max())
                    .collect::<String>()
            })
            .filter(|said| !said.trim().is_empty());
        let _ = if target == MissionState::Held {
            missions.hold_for(mission_id, event.text.as_deref().unwrap_or_default())
        } else {
            match said {
                Some(said) => missions.fail_reported(mission_id, &said),
                None => missions.transition(mission_id, target),
            }
        };
    }
    let published_state = missions
        .get(mission_id)
        .map(|mission| mission.state)
        .unwrap_or(target);
    drop(missions);
    sync_run_record(state, mission_id);
    publish_lifecycle(state, mission_id, published_state);
    Some(target)
}

/// Queues the status a Mission's new state owes its linked issues (the outbox is sent by the
/// Headquarters Station).
fn queue_issue_status(state: &DaemonState, mission_id: &str, mission_state: MissionState) {
    if matches!(mission_state, MissionState::Done | MissionState::Failed) {
        report_rerun_source_mission(state, mission_id, mission_state);
    }
    let (reason, branch) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| {
            let mission = missions.get(mission_id)?;
            let branch = mission
                .safe_house
                .as_ref()
                .and_then(|house| house.branch.clone());
            Some((mission.blocked_reason.clone(), branch))
        })
        .unwrap_or_default();
    // A Mission that ended has no review left to hear, so its pull request is no longer sought.
    let live = !matches!(
        mission_state,
        MissionState::Done | MissionState::Failed | MissionState::Blown | MissionState::Abandoned
    );
    if let Err(error) = state
        .intake
        .set_issue_branch(mission_id, branch.as_deref().filter(|_| live))
    {
        tracing::warn!(%error, "the branch of Mission {mission_id:?} was not recorded");
    }
    let Some(phase) = crate::station::issues::phase_of(mission_state, reason.as_deref()) else {
        return;
    };
    crate::station::issues::queue_status(
        state.intake.as_ref(),
        &state.roster,
        mission_id,
        phase,
        branch.as_deref(),
        state.clock.now() as f64,
    );
}

/// Tells a source's issue how a retried Mission ended: its brief is already filed, so nothing
/// else queues a report for the second ending.
fn report_rerun_source_mission(state: &DaemonState, mission_id: &str, ended: MissionState) {
    let Some(mission) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned())
    else {
        return;
    };
    if let Err(error) = crate::station::sources::report_rerun(
        state.intake.as_ref(),
        &state.roster,
        &state.station.limits().sources,
        mission_id,
        terminal_outcome(state, mission_id, &mission),
        ended == MissionState::Done,
        state.clock.now() as f64,
    ) {
        tracing::warn!(%error, "the retried Mission {mission_id:?} was not reported to its source");
    }
}

/// The Missions whose Run this process took up again from a runner, by daemon and Mission.
pub(super) static REATTACHED: Mutex<BTreeSet<(usize, String)>> = Mutex::new(BTreeSet::new());

/// Whether this process took up the Mission's Run again instead of starting it.
fn reattached_here(state: &DaemonState, mission_id: &str) -> bool {
    REATTACHED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&(daemon_key(state), mission_id.to_owned()))
}

/// The first of `denials` that names one of `core_tools`.
fn core_refusal<'a>(denials: &'a [Denial], core_tools: &[String]) -> Option<&'a str> {
    denials
        .iter()
        .map(|denial| denial.tool.as_str())
        .find(|tool| core_tools.iter().any(|core| core == tool))
}

/// What a harness says of a refused call besides the tool's name.
#[derive(serde::Deserialize)]
struct RefusedCall {
    tool: String,
    #[serde(default)]
    target: Option<String>,
}

/// The policy a refused call is said to have met when its harness does not name one.
const DENIAL_POLICY: &str = "the harness's permission rules";

/// The calls a `denied` event reports: each with its target when the harness sent them as data,
/// otherwise each tool its text names. The target is screened and cut, and no more than
/// `[denials] kept` are returned.
fn denials_of(event: &AgentEvent, limits: &crate::station::limits::DenialLimits) -> Vec<Denial> {
    let calls: Vec<RefusedCall> = event
        .data
        .as_deref()
        .and_then(|data| serde_json::from_slice(data).ok())
        .unwrap_or_else(|| {
            event
                .text
                .as_deref()
                .unwrap_or_default()
                .split(", ")
                .filter(|tool| !tool.is_empty())
                .map(|tool| RefusedCall {
                    tool: tool.to_owned(),
                    target: None,
                })
                .collect()
        });
    calls
        .into_iter()
        .take(limits.kept.or_max())
        .map(|call| Denial {
            tool: call.tool,
            target: call
                .target
                .map(|target| outbound::screen_target(&target, limits.target_bytes)),
            policy: DENIAL_POLICY.to_owned(),
        })
        .collect()
}

/// Records on the Mission the calls its harness refused in a turn, and logs them.
fn note_denied_tools(state: &DaemonState, mission_id: &str, event: &AgentEvent) {
    let text = event.text.as_deref().unwrap_or_default();
    tracing::info!("Mission {mission_id:?}: its harness refused calls of {text}");
    let denials = denials_of(event, &state.station.limits().denials);
    let noted = state
        .missions
        .lock()
        .map_err(|_| "the Mission book's lock was poisoned".to_owned())
        .and_then(|mut missions| {
            missions
                .note_denials(mission_id, denials)
                .map_err(|error| format!("{error:?}"))
        });
    if let Err(error) = noted {
        tracing::warn!(%error, "Mission {mission_id:?}: its refused tools were not recorded");
    }
}

pub(super) fn publish_lifecycle(
    state: &DaemonState,
    mission_id: &str,
    mission_state: MissionState,
) {
    #[cfg(feature = "cables-mcp")]
    if is_terminal_state(mission_state) {
        green_ink::settle_ended(state, mission_id);
    }
    queue_issue_status(state, mission_id, mission_state);
    #[cfg(feature = "publisher")]
    if let Some(state_name) = lifecycle_name(mission_state) {
        let telemetry = state
            .runs
            .lock()
            .ok()
            .and_then(|runs| runs.get(mission_id)?.telemetry.clone());
        if let Some(telemetry) = telemetry {
            let reason = held_reason(state, mission_id).or_else(|| {
                (mission_state == MissionState::Failed)
                    .then(|| order_reason(state, mission_id))
                    .flatten()
            });
            telemetry.publish_lifecycle_for(state_name, reason);
        }
    }
    #[cfg(not(feature = "publisher"))]
    let _ = (state, mission_id, mission_state);
}

/// The reason a Mission's end is published with when it failed after its harness refused calls
/// in its last turn; a Mission that finished having had calls refused says nothing of them.
#[cfg(feature = "publisher")]
pub(super) fn denied_reason(state: &DaemonState, mission_id: &str) -> Option<&'static str> {
    let missions = state.missions.lock().ok()?;
    let mission = missions.get(mission_id)?;
    (mission.state == MissionState::Failed && !mission.denials.is_empty()).then_some(DENIED_REASON)
}

/// The reason an ended run of a Sleeper's order is published with, so the board says it is an
/// order that failed rather than one Mission.
#[cfg(feature = "publisher")]
pub(super) fn order_reason(state: &DaemonState, mission_id: &str) -> Option<&'static str> {
    let missions = state.missions.lock().ok()?;
    let provenance = missions.get(mission_id)?.provenance.as_ref()?;
    (provenance.origin == crate::directorates::registry::bona_fides::Origin::Sleeper)
        .then_some(standing::ORDER_FAILED_REASON)
}

/// Why AI6 itself holds a blocked Mission, as the lifecycle reports it.
#[cfg(feature = "publisher")]
pub(super) fn held_reason(state: &DaemonState, mission_id: &str) -> Option<&'static str> {
    let missions = state.missions.lock().ok()?;
    let mission = missions.get(mission_id)?;
    if mission.state == MissionState::Held {
        return Some(verdicts::NO_APPROVAL_CODE);
    }
    if mission.state != MissionState::Blocked {
        return None;
    }
    [
        GREEN_INK_REASON,
        crate::station::issues::ISSUE_REASON,
        medical::BUDGET_REASON,
        CLEARANCE_REASON,
        crate::directorates::m::review::PLAN_REASON,
        crate::directorates::m::review::OUTPUT_REASON,
        crate::directorates::m::review::REDO_REASON,
    ]
    .into_iter()
    .find(|reason| mission.blocked_reason.as_deref() == Some(*reason))
}

#[cfg(feature = "publisher")]
pub(super) fn lifecycle_name(state: MissionState) -> Option<&'static str> {
    match state {
        MissionState::Working => Some("working"),
        MissionState::Blocked => Some("blocked"),
        MissionState::Stalled => Some("stalled"),
        MissionState::Done => Some("done"),
        MissionState::Failed => Some("failed"),
        MissionState::Blown => Some("failed"),
        MissionState::Parked => Some("parked"),
        MissionState::Quarantined => Some("quarantined"),
        MissionState::Queued => Some("queued"),
        MissionState::Abandoned => Some("abandoned"),
        MissionState::Held => Some("held"),
        MissionState::Verifying => Some("verifying"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;

    use super::super::*;

    use crate::guatiao::library::ProviderError;

    use coqui_acp_api::{Spend, UsageReport};
    use std::collections::VecDeque;
    #[cfg(unix)]
    use std::fs;

    use std::sync::Mutex;

    #[tokio::test]
    async fn a_denied_call_is_recorded_on_the_mission_and_reported() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-denied\"\n");
        #[cfg(feature = "publisher")]
        let requests = {
            let (origin, requests) = recording_gateway();
            state.publisher = Some(
                Publisher::start(PublisherConfig::try_new(&origin, "test-token").unwrap()).unwrap(),
            );
            requests
        };
        #[cfg(not(feature = "publisher"))]
        let _ = &mut state;
        start_mission_by_id(&state, "mission-1").await;
        wait_for_done(&state, "mission-1").await;
        assert_eq!(
            mission_state(&state, "mission-1")
                .denials
                .iter()
                .map(|denial| (denial.tool.as_str(), denial.target.as_deref()))
                .collect::<Vec<_>>(),
            [("Write", Some("/work/a.txt")), ("Bash", None)]
        );
        // The turn's end said nothing, so what was streamed last is the Run's report.
        let run = run_hold(&state, "mission-1").expect("the Mission has its Run");
        let report = state.intake.final_report(&run.id).unwrap();
        assert_eq!(
            report.map(|report| report.text).as_deref(),
            Some("Two calls were refused; the rest is finished.")
        );
        // The state changes just before its event is queued.
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        let mut kinds = Vec::new();
        while !kinds.iter().any(|kind| kind == "completed") {
            assert!(std::time::Instant::now() < deadline, "{kinds:?}");
            match pop_event(&state, "mission-1") {
                Some(event) => {
                    if event.kind == DENIED_EVENT {
                        assert_eq!(event.text.as_deref(), Some("Write, Bash"));
                    }
                    kinds.push(event.kind);
                }
                None => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
        let denied = kinds.iter().position(|kind| kind == DENIED_EVENT).unwrap();
        let completed = kinds.iter().position(|kind| kind == "completed").unwrap();
        assert!(denied < completed, "{kinds:?}");
        #[cfg(feature = "publisher")]
        {
            let done = wait_for_publication(&requests, |path, body| {
                path.contains("/lifecycle/") && body["state"] == "done"
            })
            .expect("the end is published");
            assert!(
                done.get("reason").is_none_or(|reason| reason.is_null()),
                "a Mission that finished does not say it was denied: {done}"
            );
        }
    }

    #[tokio::test]
    async fn a_turn_the_harness_began_by_itself_leaves_the_mission_working() {
        let mission = "own-turn";
        let (state, run) = mock_run_state(
            mission,
            RunGate::default(),
            None,
            VecDeque::from([
                AgentEvent::new(
                    "text",
                    Some("the build in the background is over".to_owned()),
                ),
                AgentEvent::new(crate::OWN_TURN_EVENT, None),
            ]),
        );
        spawn_event_pump(state.clone(), mission.to_owned(), run);
        tokio::time::timeout(Duration::from_secs(30), async {
            while queued_kinds(&state, mission) != ["text", crate::OWN_TURN_EVENT] {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("both are among the Run's events");
        // The pump has read past them: it takes the message that waits, and its end is the Mission's.
        assert_eq!(mission_state(&state, mission).state, MissionState::Working);
        assert!(state.runs.lock().unwrap().contains_key(mission));
        state.stopping.store(true, Ordering::Release);
    }

    #[tokio::test]
    async fn a_harness_a_signal_ended_is_a_lost_run_and_one_that_exited_is_a_failed_one() {
        for (mission, said, kind) in [
            (
                "killed-run",
                "Claude Code was ended by signal 15 before completing the Run",
                "lost",
            ),
            (
                "exited-run",
                "Claude Code exited with code 1 before completing the Run",
                "failed",
            ),
        ] {
            let (state, run) = mock_run_state(
                mission,
                RunGate::default(),
                None,
                VecDeque::from([AgentEvent::new("failed", Some(said.to_owned()))]),
            );
            spawn_event_pump(state.clone(), mission.to_owned(), run);
            let seen = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let kinds = queued_kinds(&state, mission);
                    if kinds.iter().any(|queued| queued == kind) {
                        break kinds;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await;
            state.stopping.store(true, Ordering::Release);
            let seen = seen.unwrap_or_else(|_| panic!("{mission}: no {kind} event"));
            assert!(
                seen.iter()
                    .all(|queued| queued != if kind == "lost" { "failed" } else { "lost" }),
                "{mission}: {seen:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_trial_that_reports_nothing_stops_at_its_time_limit() {
        let mission = "trial-time";
        let mut trial = crate::directorates::registry::trials::example_trial();
        trial.budget.seconds = std::num::NonZeroU64::new(1).unwrap();
        let (state, run) =
            mock_run_state(mission, RunGate::default(), Some(trial), VecDeque::new());
        spawn_event_pump(state.clone(), mission.to_owned(), run);
        let finished = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if mission_state(&state, mission).state == MissionState::Failed {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        state.stopping.store(true, Ordering::Release);
        assert!(finished.is_ok(), "the time limit did not stop the Run");
    }

    #[tokio::test]
    async fn trial_budget_stops_and_closes_a_working_stand_in_run() {
        let mission = "trial-budget";
        let trial = crate::directorates::registry::trials::example_trial();
        let mut spend = Spend::new("spend");
        spend.input = trial.budget.tokens.get() + 1;
        let mut report = UsageReport::new();
        report.spend = Some(spend);
        let mut event = AgentEvent::new("model-usage", None);
        event.report = Some(report);
        let (state, run) = mock_run_state(
            mission,
            RunGate::default(),
            Some(trial),
            VecDeque::from([event]),
        );
        spawn_event_pump(state.clone(), mission.to_owned(), run);
        let finished = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if mission_state(&state, mission).state == MissionState::Failed {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        state.stopping.store(true, Ordering::Release);
        assert!(
            finished.is_ok(),
            "the trial budget did not stop the stand-in Run"
        );
        assert!(!state.runs.lock().unwrap().contains_key(mission));
        assert!(
            mission_state(&state, mission)
                .reported_failure
                .unwrap()
                .contains("trial budget")
        );
    }

    #[tokio::test]
    async fn operator_message_resets_the_watchdog_before_the_run_stalls() {
        let mission_id = MissionId::try_new("mission-quiet").unwrap();
        let (state, run) = quiet_run_state(mission_id.as_str(), RunGate::default());

        spawn_event_pump_with_monitor(
            state.clone(),
            mission_id.to_string(),
            run,
            // Wide margins: on a loaded runner the test task can lag the pump by a second.
            Watchdog::new(std::time::Duration::from_secs(3)),
        );
        tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
        assert_eq!(
            send_message(
                State(state.clone()),
                axum::extract::Path(mission_id.to_string()),
                Json(SendMessage {
                    text: "continue".to_owned(),
                }),
            )
            .await
            .unwrap(),
            StatusCode::ACCEPTED
        );
        tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get(mission_id.as_str())
                .unwrap()
                .state,
            MissionState::Working,
            "the deadline must restart when the operator message is accepted"
        );
        let event_pumps = std::mem::take(&mut *state.event_pumps.lock().unwrap());
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            for event_pump in event_pumps {
                event_pump.await.unwrap();
            }
        })
        .await
        .expect("quiet Run should reach the Watchdog deadline");

        let events = state
            .events
            .lock()
            .unwrap()
            .get(mission_id.as_str())
            .map(|queue| {
                queue
                    .iter()
                    .map(|event| event.kind.clone())
                    .collect::<Vec<_>>()
            });
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get(mission_id.as_str())
                .unwrap()
                .state,
            MissionState::Stalled,
            "events seen: {events:?}; Run still registered: {}; Mission: {:?}",
            state.runs.lock().unwrap().contains_key(mission_id.as_str()),
            state.missions.lock().unwrap().get(mission_id.as_str())
        );
        assert!(
            state
                .runs
                .lock()
                .unwrap()
                .get(mission_id.as_str())
                .is_none()
        );
        assert_eq!(
            pop_event(&state, mission_id.as_str()).unwrap().kind,
            "stalled"
        );
    }

    /// A harness hung on an open connection: every poll answers an event that carries nothing.
    struct ChattyRun {
        run_id: RunId,
    }

    impl AgentSession for ChattyRun {
        fn session_id(&self) -> Result<Option<String>, ProviderError> {
            Ok(Some(self.run_id.to_string()))
        }

        fn send_message(&self, _message: AgentMessage) -> Result<(), ProviderError> {
            Ok(())
        }

        fn next_event(&self, _timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
            std::thread::sleep(Duration::from_millis(10));
            Ok(Some(AgentEvent::new("working", None)))
        }

        fn interrupt(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        fn close(&self) -> Result<(), ProviderError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_run_whose_stream_only_says_working_stalls_at_the_stall_timeout() {
        let mission_id = MissionId::try_new("mission-chatty").unwrap();
        let (state, _quiet) = quiet_run_state(mission_id.as_str(), RunGate::default());
        let chatty = Arc::new(Mutex::new(
            ChattyRun {
                run_id: RunId::try_new("provider-id-quiet").unwrap(),
            }
            .into_object(),
        ));
        // The pump serves only the Run the Station has registered.
        state
            .runs
            .lock()
            .unwrap()
            .get_mut(mission_id.as_str())
            .unwrap()
            .run = chatty.clone();

        spawn_event_pump_with_monitor(
            state.clone(),
            mission_id.to_string(),
            chatty,
            Watchdog::new(std::time::Duration::from_secs(3)),
        );
        let event_pumps = std::mem::take(&mut *state.event_pumps.lock().unwrap());
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            for event_pump in event_pumps {
                event_pump.await.unwrap();
            }
        })
        .await
        .expect("a stream that only says working should reach the stall deadline");

        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get(mission_id.as_str())
                .unwrap()
                .state,
            MissionState::Stalled
        );
        let mut kinds = Vec::new();
        while let Some(event) = pop_event(&state, mission_id.as_str()) {
            kinds.push(event.kind);
        }
        assert!(kinds.iter().any(|kind| kind == "stalled"), "{kinds:?}");
    }

    #[tokio::test]
    async fn a_tool_the_operation_lists_exposes_the_run_and_a_later_run_inherits_it() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "[operation.G.exposure]\ntools = [\"WebFetch\"]\n",
            "[agent.007]\nhandler = \"mock-spend\"\n[agent.007.env]\nMOCK_TOOLS = \"Read,WebFetch\"\n",
        );
        start_mission_one(&state).await;
        let seen = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if !exposure_sources(&state, "mission-1").is_empty() {
                    return exposure_sources(&state, "mission-1");
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the tool call exposes the Run");
        assert_eq!(
            seen,
            ["tool:WebFetch"],
            "Read is not on the Operation's list"
        );
        let announced = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                while let Some(event) = pop_event(&state, "mission-1") {
                    if event.kind == "exposed" {
                        return event.text;
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the exposure is announced");
        assert_eq!(announced.as_deref(), Some("tool:WebFetch"));

        // The Mission's next Run starts with the same exposure.
        let mission = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();
        let gate = medical::open_gate(&state, &mission);
        assert_eq!(
            gate.exposures()
                .into_iter()
                .map(|e| e.source)
                .collect::<Vec<_>>(),
            ["tool:WebFetch"]
        );
        state.stopping.store(true, Ordering::Release);
    }

    #[test]
    fn a_proposal_from_an_exposed_run_carries_its_exposure_into_the_mission() {
        let mut brief = crate::Brief {
            title: "Child".to_owned(),
            body: String::new(),
            id: "agent-proposal".to_owned(),
            mission_id: None,
            handle: None,
            name: None,
            source: "ai6-agent-proposal".to_owned(),
            operation: Some("G".to_owned()),
            agent: None,
            role: None,
            tags: Vec::new(),
            stations: Vec::new(),
            web: None,
            priority: 0,
            url: None,
            data: crate::BriefData::default(),
            created: String::new(),
            version: 1,
            provenance: None,
        };
        assert!(medical::brief_exposure(&brief, &Default::default()).is_empty());
        brief.data.exposure = Some(vec!["brief:source".to_owned(), "cable:008".to_owned()]);
        assert_eq!(
            medical::brief_exposure(&brief, &Default::default()),
            ["brief:source", "cable:008"]
        );
    }

    #[tokio::test]
    async fn crossing_warn_at_is_reported_and_the_limit_blocks_the_mission_with_reason_budget() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "[operation.G.budget]\nmission_cost_usd = 0.01\n",
            "[agent.007]\nhandler = \"mock-spend\"\n[agent.007.env]\nMOCK_USAGE = \"100:10:5000,250:30:8500,300:40:10500\"\n",
        );
        start_mission_one(&state).await;
        wait_for_state(&state, "mission-1", MissionState::Blocked).await;

        let mission = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();
        assert_eq!(mission.blocked_reason.as_deref(), Some("budget"));
        assert!(state.runs.lock().unwrap().is_empty(), "the Run is stopped");
        let mut notices = Vec::new();
        while let Some(event) = pop_event(&state, "mission-1") {
            if event.kind == "budget" {
                notices.push(event.text.unwrap());
            }
        }
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(notices[0].contains("is near") && notices[0].contains("mission_cost_usd"));
        assert!(notices[1].contains("reached") && notices[1].contains("$0.01"));
        let actions: Vec<_> = state
            .intake
            .list_audit(10)
            .unwrap()
            .into_iter()
            .map(|entry| entry.action)
            .collect();
        assert!(actions.contains(&"budget.warn".to_owned()), "{actions:?}");
        assert!(actions.contains(&"budget.limit".to_owned()), "{actions:?}");
        let usage = state
            .intake
            .mission_usage(Some("G"), "mission-1")
            .unwrap()
            .unwrap();
        assert_eq!(usage.total.cost_micro_usd, 10_500);
    }

    #[tokio::test]
    async fn without_a_budget_nothing_is_stopped_however_much_is_spent() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-spend\"\n[agent.007.env]\nMOCK_USAGE = \"100:10:5000000000,900:90:9000000000\"\n",
        );
        start_mission_one(&state).await;
        wait_for_usage(&state, "mission-1", |usage| usage.total.input == 900).await;
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .state,
            MissionState::Working
        );
        state.stopping.store(true, Ordering::Release);
    }

    #[tokio::test]
    async fn a_mission_cost_limit_becomes_the_harness_spend_ceiling() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "[operation.G.budget]\nmission_cost_usd = 2.0\n",
            "[agent.007]\nhandler = \"mock-spend\"\n[agent.007.env]\nMOCK_USAGE = \"1:1:500000\"\n",
        );
        assert_eq!(
            medical::remaining_mission_cost(&state, "mission-1"),
            Some(2_000_000)
        );
        start_mission_one(&state).await;
        wait_for_usage(&state, "mission-1", |usage| {
            usage.total.cost_micro_usd == 500_000
        })
        .await;
        assert_eq!(
            medical::remaining_mission_cost(&state, "mission-1"),
            Some(1_500_000)
        );
        assert_eq!(
            medical::remaining_mission_cost(&state, "mission-2"),
            Some(2_000_000)
        );
        state.stopping.store(true, Ordering::Release);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrapped_harness_holds_its_credentials_in_memory_and_the_theater_disk_never_does() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("work");
        fs::create_dir_all(&work).unwrap();
        let theater = Theater::new(
            "box",
            TheaterAccess::Transport(crate::TransportAccess::new("shell")),
        )
        .harness("mock-lines")
        .workdir(work.to_string_lossy().into_owned());
        let (mut state, _link, _forwards) = shell_station(root.path(), theater, "mock-lines", None);
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(credential_loadouts())
            .build();
        state
            .missions
            .lock()
            .unwrap()
            .record_loadouts("mission-1", &["007".to_owned()])
            .unwrap();
        // The harness says how long its credential is, never what it is.
        let script = "echo \"forge ${#FORGE_TOKEN}\"; echo \"release ${RELEASE_TOKEN:-absent}\"; \
                      sleep 0.2";
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::from([("MOCK_LINES_SCRIPT".to_owned(), script.to_owned())]),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        let mut lines = Vec::new();
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                match pop_event(&state, "mission-1") {
                    Some(event) if event.kind == "completed" => break,
                    Some(event) => lines.extend(event.text),
                    None => tokio::time::sleep(Duration::from_millis(5)).await,
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the Run did not complete: {lines:?}"));
        assert_eq!(
            lines,
            [
                format!("forge {}", "fake-forge-token-0451".len()),
                "release absent".to_owned()
            ]
        );
        wait_for_done(&state, "mission-1").await;
        let home = root.path().join("home");
        assert!(
            home.join(".ai6/detached").is_dir(),
            "the harness ran wrapped"
        );
        assert_eq!(
            files_holding(root.path(), "fake-forge-token"),
            Vec::<PathBuf>::new(),
            "the credential passed through a FIFO and was never written on the Theater"
        );
        assert!(state.station.credentials.issued_for("mission-1").is_empty());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrapped_harness_out_of_reach_past_the_grace_is_lost_not_waited_on_forever() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("work");
        fs::create_dir_all(&work).unwrap();
        let theater = Theater::new(
            "box",
            TheaterAccess::Transport(crate::TransportAccess::new("shell")),
        )
        .harness("mock-lines")
        .workdir(work.to_string_lossy().into_owned());
        let (mut state, link, _forwards) = shell_station(root.path(), theater, "mock-lines", None);
        fs::write(
            root.path().join("operations.toml"),
            "[operation.G]\ntheater = \"box\"\nlost_after_secs = 1\n",
        )
        .unwrap();
        state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());
        // Long enough to outlast the outage, short enough to end on its own after the test.
        let script =
            "i=1; while [ $i -le 200 ]; do echo \"tick $i\"; i=$((i + 1)); sleep 0.05; done";
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::from([("MOCK_LINES_SCRIPT".to_owned(), script.to_owned())]),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        let hold = state
            .missions
            .lock()
            .unwrap()
            .operation("mission-1")
            .and_then(|manifest| manifest.run)
            .unwrap();
        let state_of = |state: &DaemonState| {
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .map(|mission| mission.state)
        };
        tokio::time::timeout(Duration::from_secs(30), async {
            while pop_event(&state, "mission-1").is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the wrapped harness speaks");

        // The link drops and stays down: the Station gives the Run up after the grace.
        // With no brief to hand back, the Mission fails.
        link.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(30), async {
            while state_of(&state) != Some(MissionState::Failed) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the Mission is {:?}", state_of(&state)));
        let record = state.intake.run(&hold.id).unwrap().unwrap();
        assert_eq!(record.status, RunStatus::Lost);
        let reason = record.lost.unwrap();
        assert!(reason.contains("out of reach for 1s"), "{reason}");
        assert!(!state.runs.lock().unwrap().contains_key("mission-1"));
        link.store(false, Ordering::Release);
    }
}
