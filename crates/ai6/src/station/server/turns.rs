//! A person's messages to a running Mission and its interruptions.

use super::*;

pub(super) async fn send_message(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
    Json(request): Json<SendMessage>,
) -> Result<StatusCode, ApiErrorResponse> {
    if state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .get(&mission_id)
        .is_some_and(|mission| mission.trial.is_some())
    {
        return Err(conflict("an active trial cannot take additional prompts"));
    }
    let (run, watchdog, gate) = state
        .runs
        .lock()
        .map_err(|_| internal_error())?
        .get(&mission_id)
        .map(|operation| {
            (
                operation.run.clone(),
                operation.watchdog.clone(),
                operation.gate.clone(),
            )
        })
        .ok_or_else(|| mission_error(MissionError::NotFound))?;
    let ledger_text = request.text.clone();
    let worker_gate = gate.clone();
    tokio::task::spawn_blocking(move || {
        worker_gate
            .lock(&run)
            .map_err(|_| "Run lock was poisoned".to_owned())?
            .send_message(AgentMessage { text: request.text })
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| runtime_error(format!("message worker failed: {error}")))?
    .map_err(provider_error)?;
    state
        .ledgers
        .prompt(&state, &mission_id, None, &ledger_text);
    watchdog.record_operator_input();
    let revived = {
        let mut missions = state.missions.lock().map_err(|_| internal_error())?;
        let (current, waits_for_green_ink) = missions
            .get(&mission_id)
            .map(|mission| {
                (
                    mission.state,
                    matches!(
                        mission.blocked_reason.as_deref(),
                        Some(GREEN_INK_REASON | crate::station::issues::ISSUE_REASON)
                    ),
                )
            })
            .ok_or_else(|| mission_error(MissionError::NotFound))?;
        // Checked under the Mission book lock: a closing Run sets its gate before its
        // final transition, so this cannot undo a stall or leave a Mission without a Run.
        // A message does not end a wait for green ink; only the decision does.
        let revive = matches!(current, MissionState::Blocked | MissionState::Stalled)
            && !waits_for_green_ink
            && !gate.is_closing();
        if revive {
            missions
                .transition(&mission_id, MissionState::Working)
                .map_err(mission_error)?;
            watchdog.resume();
        }
        revive
    };
    if revived {
        publish_lifecycle(&state, &mission_id, MissionState::Working);
    }
    Ok(StatusCode::ACCEPTED)
}

pub(super) async fn interrupt_mission(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
) -> Result<Json<Mission>, ApiErrorResponse> {
    let (run, gate) = state
        .runs
        .lock()
        .map_err(|_| internal_error())?
        .get(&mission_id)
        .map(|operation| (operation.run.clone(), operation.gate.clone()))
        .ok_or_else(|| mission_error(MissionError::NotFound))?;
    let before = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .get(&mission_id)
        .map(|mission| mission.state);
    // Blocked before the harness hears of it: it may answer at once, and the event pump must read
    // the end of its turn as the end of an interrupted one.
    let mission = hold_for_interrupt(&state, &mission_id).map_err(mission_error)?;
    let interrupted = tokio::task::spawn_blocking(move || {
        gate.lock(&run)
            .map_err(|_| "Run lock was poisoned".to_owned())?
            .interrupt()
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| runtime_error(format!("interrupt worker failed: {error}")))
    .and_then(|interrupted| {
        interrupted.map_err(|error| {
            tracing::warn!(%error, "Mission {mission_id:?}: the interrupt failed");
            provider_error(error)
        })
    });
    if let Err(error) = interrupted {
        if before == Some(MissionState::Working) {
            release_interrupt_hold(&state, &mission_id);
        }
        return Err(error);
    }
    publish_lifecycle(&state, &mission_id, mission.state);
    Ok(Json(mission))
}

/// What Ctrl-C typed in a Run view does before it interrupts the harness.
#[cfg(feature = "publisher")]
pub(super) fn typed_interrupt(
    state: &DaemonState,
    mission_id: &str,
) -> Box<dyn Fn() + Send + Sync> {
    let (state, mission_id) = (state.clone(), mission_id.to_owned());
    Box::new(move || {
        if let Ok(mission) = hold_for_interrupt(&state, &mission_id) {
            publish_lifecycle(&state, &mission_id, mission.state);
        }
    })
}

/// Blocks a Mission whose turn is being interrupted, unless it already waits on something else,
/// and stops judging its Run: waiting for an operator is not a stall.
fn hold_for_interrupt(state: &DaemonState, mission_id: &str) -> Result<Mission, MissionError> {
    let mission = {
        let mut missions = state.missions.lock().map_err(|_| MissionError::NotFound)?;
        let waiting = missions
            .get(mission_id)
            .ok_or(MissionError::NotFound)?
            .clone();
        match (waiting.state, waiting.blocked_reason.as_deref()) {
            (MissionState::Blocked, Some(_)) => waiting,
            (MissionState::Working | MissionState::Blocked, _) => {
                missions.block_for(mission_id, INTERRUPTED_REASON)?
            }
            _ => missions.transition(mission_id, MissionState::Blocked)?,
        }
    };
    if mission.blocked_reason.as_deref() == Some(INTERRUPTED_REASON)
        && let Ok(runs) = state.runs.lock()
        && let Some(operation) = runs.get(mission_id)
    {
        operation.watchdog.pause();
    }
    sync_run_record(state, mission_id);
    Ok(mission)
}

/// Takes back [`hold_for_interrupt`] when the harness could not be told.
fn release_interrupt_hold(state: &DaemonState, mission_id: &str) {
    if let Ok(mut missions) = state.missions.lock() {
        let _ = missions.transition(mission_id, MissionState::Working);
    }
    if let Ok(runs) = state.runs.lock()
        && let Some(operation) = runs.get(mission_id)
    {
        operation.watchdog.resume();
    }
    sync_run_record(state, mission_id);
}

/// Stops the Run of a Mission whose interrupted turn just ended, however the harness reported
/// that: a turn cut short is not the Mission's end. `false` when the Mission is not waiting on an
/// interrupt, or when no Run was reported and so nothing could ever resume it.
pub(super) fn end_interrupted_turn(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) -> bool {
    let interrupted = state.missions.lock().is_ok_and(|missions| {
        missions.get(mission_id).is_some_and(|mission| {
            mission.state == MissionState::Blocked
                && mission.blocked_reason.as_deref() == Some(INTERRUPTED_REASON)
                && !mission.run_ids.is_empty()
        })
    });
    if interrupted {
        stop_run_keeping_mission(state, mission_id, run);
        sync_run_record(state, mission_id);
    }
    interrupted
}

pub(super) async fn next_event(
    State(state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
    axum::extract::Query(query): axum::extract::Query<EventQuery>,
) -> Result<Json<MissionEvent>, ApiErrorResponse> {
    let asked = Duration::from_millis(u64::try_from(query.timeout_ms.unwrap_or(0)).unwrap_or(0));
    let wait = asked.min(state.station.limits().api.event_wait.0);
    if state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .get(&mission_id)
        .is_none()
    {
        return Err(mission_error(MissionError::NotFound));
    }
    let event = if wait.is_zero() {
        pop_event(&state, &mission_id)
    } else {
        tokio::time::timeout(wait, async {
            loop {
                let notified = state.event_ready.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if let Some(event) = pop_event(&state, &mission_id) {
                    return Some(event);
                }
                notified.await;
            }
        })
        .await
        .unwrap_or(None)
    };
    let mission = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .get(&mission_id)
        .cloned()
        .ok_or_else(|| mission_error(MissionError::NotFound))?;
    Ok(Json(MissionEvent { mission, event }))
}
