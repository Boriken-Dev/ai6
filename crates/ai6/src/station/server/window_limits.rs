//! A model's full window or usage limit: compacting, handing off to another agent, parking the Mission.

use super::*;

/// Sent to a resumed Run so it carries on after its quota reset; a resumed
/// harness otherwise waits for input.
pub(super) const LIMIT_RESET_MESSAGE: &str =
    "The provider usage limit has reset. Continue the task where you left off.";

/// Whether `event` is a limit the provider reports as following the work and not the account (a
/// context window): waiting for a reset, another account or another Agent meets it again, and only
/// a conversation that starts over, from what was kept of it, can go on.
pub(in super::super) fn fills_the_window(event: &AgentEvent) -> bool {
    event.kind == LIMIT_EVENT && event.limit.as_ref().is_some_and(|hit| !hit.can_continue())
}

/// The turn a full context window ended for good: a failure that says why.
pub(in super::super) fn failed_for_the_window(event: AgentEvent) -> AgentEvent {
    let said = event.text.as_deref().unwrap_or_default();
    AgentEvent {
        kind: "failed".to_owned(),
        text: Some(format!(
            "the conversation does not fit its model's context window, even carried into a fresh session: {said}"
        )),
        ..event
    }
}

/// A Run whose conversation filled its model's context window, shortened in its running session
/// (compacted, else cleared) and told to go on, as the first of the steps `[harness] compaction`
/// allows. `false` when the Station is set to start a fresh Run, or the session can do neither, and
/// the Run is closed for the Mission's fresh one.
pub(super) fn shorten_for_window(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    tracker: &mut UsageTracker,
    notes: &recovery::Notes,
) -> bool {
    let mode = state.station.limits().harness.compaction;
    if mode == crate::station::limits::CompactionMode::Fresh {
        return false;
    }
    let Ok(guard) = run.lock() else {
        return false;
    };
    let mission = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned());
    let operation = mission
        .as_ref()
        .and_then(|mission| mission.operation_id.clone());
    let declared = state
        .runs
        .lock()
        .ok()
        .and_then(|runs| runs.get(mission_id).map(|run| run.handler_provider.clone()))
        .map_or_else(crate::SessionCommands::none, |handler| {
            compaction::declared(state, &handler, None)
        });
    let plan = compaction::Plan {
        declared: &declared,
        mode,
        size: None,
        limit: compaction_size(state, mission.as_ref()),
        pending_end: true,
        wait: state.station.limits().harness.compact_wait.get(),
    };
    let done = compaction::shorten(
        &**guard,
        &plan,
        |event| {
            if let Some(reported) = crate::directorates::medical::usage::spend_of(event) {
                medical::record_usage(state, mission_id, tracker, reported);
            }
        },
        || state.stopping.load(Ordering::Acquire),
    );
    let (step, says, sent) = match done {
        Ok(done) => {
            let text = if done.step == compaction::Step::Cleared {
                standing::after_clear(
                    "filled its model's context window",
                    &notes.lines(),
                    &mission.as_ref().map(Mission::task).unwrap_or_default(),
                )
            } else {
                "Your conversation was compacted to make room. Continue the task where you left off."
                    .to_owned()
            };
            let ledger_text = text.clone();
            let sent = guard.send_message(AgentMessage { text });
            if sent.is_ok() {
                state.ledgers.prompt(state, mission_id, None, &ledger_text);
            }
            (
                done.step,
                done.says(),
                sent.map_err(|error| error.to_string()),
            )
        }
        Err(refused) => {
            standing::note_shortened(
                state,
                (operation.as_deref(), mission_id),
                "compaction",
                compaction::Step::Fresh,
                compaction::says(compaction::Step::Fresh, None, None, &refused.reasons),
                None,
            );
            return false;
        }
    };
    standing::note_shortened(
        state,
        (operation.as_deref(), mission_id),
        "compaction",
        step,
        says,
        None,
    );
    if let Err(error) = sent {
        tracing::warn!(
            "Mission {mission_id:?}: the work was not resumed after {}: {error}",
            step.word()
        );
        return false;
    }
    true
}

/// The size at which the Mission's Agent's conversation compacts, for a compaction to be held to.
fn compaction_size(state: &DaemonState, mission: Option<&Mission>) -> Option<u64> {
    let mission = mission?;
    let agent = state
        .roster
        .agent(
            mission.operation_id.as_deref(),
            mission.agent_id.as_deref()?,
        )
        .ok()?;
    compaction::threshold(
        &state.station.limits().harness,
        compaction::smallest_cap(&agent),
    )
}

/// Whether a Mission whose Run filled its context window may start over in a fresh Run: it has an
/// Agent to run, and the Run is not already the fresh one a full window started.
pub(super) fn can_compact(state: &DaemonState, mission_id: &str) -> bool {
    let has_agent = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| {
            missions
                .get(mission_id)
                .and_then(|mission| mission.agent_id.clone())
        })
        .is_some();
    let started_over = run_hold(state, mission_id)
        .and_then(|hold| state.intake.run(&hold.id).ok().flatten())
        .and_then(|record| record.predecessor)
        .and_then(|id| state.intake.run(&id).ok().flatten())
        .and_then(|before| before.result)
        .is_some_and(|result| result.reason.as_deref() == Some(RunResult::WINDOW_FULL));
    has_agent && !started_over
}

/// Ends a Run whose conversation filled its model's context window and queues the Mission again
/// for the same Agent as a fresh Run, which is given the brief and what the old Run last did. The
/// harness's own compaction, where it has one, has already had its chance. The turn is retried
/// once: a fresh Run that fills the window too fails ([`can_compact`]).
pub(super) fn handle_full_window(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    event: AgentEvent,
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
    if let Ok(run) = operation.run.lock() {
        let _ = run.interrupt();
        let _ = run.close();
    }
    let agent = state.missions.lock().ok().and_then(|missions| {
        missions
            .get(mission_id)
            .and_then(|mission| mission.agent_id.clone())
    });
    if let Some(agent) = agent
        && hand_off_for(state, mission_id, agent, RunResult::WINDOW_FULL)
    {
        tracing::info!(
            "Mission {mission_id:?} filled its context window; starting a fresh Run with what it last did"
        );
        queue_event(state, mission_id, event);
    }
}

/// Stops a Run a provider limit ended, then parks the Mission until the quota resets or,
/// when the Operation asks for it and another qualified Agent is available, hands it to
/// that Agent as a new run. The safe house stays: either way the work continues in it.
pub(super) fn handle_limit(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    event: AgentEvent,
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
    if let Ok(run) = operation.run.lock() {
        let _ = run.interrupt();
        let _ = run.close();
    }
    let Some(mission) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned())
    else {
        return;
    };
    let policy = mission
        .operation_id
        .as_deref()
        .and_then(|id| state.roster.operation(id).ok())
        .map_or(
            (OnLimit::default(), DEFAULT_LIMIT_FALLBACK_SECS),
            |operation| (operation.on_limit, operation.limit_fallback_secs),
        );
    let resets_at = event.limit.as_ref().and_then(|limit| limit.resets_at);
    let retry_after = event
        .limit
        .as_ref()
        .and_then(|limit| limit.retry_after)
        .map(|wait| wait.as_secs());
    let lifts = event
        .limit
        .as_ref()
        .and_then(|limit| lifts_at(state.clock.now(), limit));
    // A login the provider refused is no allowance to wait out: the account needs a person.
    let sign_in = event
        .limit
        .as_ref()
        .filter(|limit| crate::needs_sign_in(limit))
        .map(|limit| {
            limit
                .text
                .as_deref()
                .unwrap_or("the provider refused the login")
        });
    // The limited account is marked and freed whatever the policy.
    let (rotation, waits_on) = accounts::on_limit(state, &mission, lifts, policy.1, sign_in);

    if policy.0 == OnLimit::Rotate {
        match rotation {
            // Parked until now: the next scheduler pass resumes it on another account.
            accounts::Rotation::Resume => {
                let now = state.clock.now();
                if park_mission(state, mission_id, now) {
                    tracing::info!(
                        "Mission {mission_id:?} hit a provider limit; resuming its Run on another account"
                    );
                    queue_event(state, mission_id, event);
                    return;
                }
            }
            accounts::Rotation::Retry => {
                if let Some(agent) = mission.agent_id.clone()
                    && hand_off(state, mission_id, agent)
                {
                    tracing::info!(
                        "Mission {mission_id:?} hit a provider limit; trying again on another account"
                    );
                    queue_event(state, mission_id, event);
                    return;
                }
            }
            accounts::Rotation::Unpooled | accounts::Rotation::Wait => {}
        }
    }

    if policy.0 == OnLimit::Backup
        && let Some(agent) = backup_agent(state, &mission, &operation.handler_provider)
        && hand_off(state, mission_id, agent.id.clone())
    {
        tracing::info!(
            "Mission {mission_id:?} hit a provider limit; posting Agent {:?} as a new run",
            agent.id
        );
        queue_event(state, mission_id, event);
        return;
    }

    let grace = state
        .station
        .limits()
        .accounts
        .reset_grace
        .0
        .as_secs_f64()
        .ceil() as i64;
    let until = parked_until(state.clock.now(), resets_at, retry_after, policy.1, grace);
    if park_mission_on(state, mission_id, until, waits_on) {
        queue_event(state, mission_id, event);
    }
}

/// Queues an interrupted Mission again for `agent` as a new run and closes the run
/// it replaces; the next start records the replacement. Whether it was queued.
pub(super) fn hand_off(state: &DaemonState, mission_id: &str, agent: String) -> bool {
    hand_off_for(state, mission_id, agent, RunResult::HANDED_OFF)
}

/// [`hand_off`], the replaced Run's result naming `reason`.
fn hand_off_for(state: &DaemonState, mission_id: &str, agent: String, reason: &str) -> bool {
    // Taken before the requeue: once queued, a scheduler pass may record the next run.
    let replaced = run_hold(state, mission_id);
    let handed_off = state
        .missions
        .lock()
        .ok()
        .is_some_and(|mut missions| missions.requeue_for(mission_id, agent).is_ok());
    if handed_off
        && let Some(hold) = replaced
        && let Err(error @ (RunError::Stale | RunError::HeldBy(_) | RunError::BriefMoved { .. })) =
            state.intake.update_run(
                &hold.id,
                &state.station_id,
                hold.fence,
                RunUpdate::default()
                    .result(RunResult::new(MissionState::Abandoned).reason(Some(reason.to_owned())))
                    .status(RunStatus::Ended),
            )
    {
        note_fenced(state, mission_id, &hold, "hand-off", &error);
    }
    handed_off
}

/// Parks a Mission until `until` (Unix seconds) and records it; whether it was parked.
pub(super) fn park_mission(state: &DaemonState, mission_id: &str, until: i64) -> bool {
    park_mission_on(state, mission_id, until, None)
}

/// Parks as [`park_mission`], waiting on the pool account whose limit stopped the Mission when
/// it is given; parked again without one, a Mission keeps what it waits on.
fn park_mission_on(
    state: &DaemonState,
    mission_id: &str,
    until: i64,
    on: Option<crate::directorates::m::mission::ParkedOn>,
) -> bool {
    let parked = state
        .missions
        .lock()
        .ok()
        .is_some_and(|mut missions| missions.park_on(mission_id, until, on).is_ok());
    if parked {
        sync_run_record(state, mission_id);
        publish_lifecycle(state, mission_id, MissionState::Parked);
    }
    parked
}

/// The next qualified Agent whose handler is not the one that hit the limit.
fn backup_agent(
    state: &DaemonState,
    mission: &Mission,
    limited_handler: &str,
) -> Option<roster::Agent> {
    let handlers = available_handlers(state)
        .into_iter()
        .filter(|handler| handler != limited_handler)
        .collect::<Vec<_>>();
    agents::select(
        state,
        mission.operation_id.as_deref(),
        mission.role_id.as_deref(),
        &[],
        Some(&handlers),
        &[],
    )
    .ok()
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
    fn only_a_limit_that_follows_the_work_fills_the_window() {
        let limited = |hit: Option<LimitHit>| AgentEvent {
            kind: LIMIT_EVENT.to_owned(),
            text: Some("the limit".to_owned()),
            data: None,
            limit: hit,
            tools: Vec::new(),
            report: None,
        };
        let window = LimitHit::new(0)
            .kind(LimitKind::ContextWindow)
            .continuable(false);
        assert!(fills_the_window(&limited(Some(window.clone()))));
        let ended = failed_for_the_window(limited(Some(window.clone())));
        assert_eq!(ended.kind, "failed");
        assert!(
            ended
                .text
                .as_deref()
                .unwrap()
                .contains("even carried into a fresh session")
        );
        assert!(ended.limit.is_some(), "the report stays with the event");

        // A quota, or a limit that says nothing of its kind, is the account's.
        let quota = LimitHit::new(0)
            .kind(LimitKind::UsageQuota)
            .continuable(true);
        for hit in [Some(quota), Some(LimitHit::new(0)), None] {
            assert!(!fills_the_window(&limited(hit)));
        }
        // Only a limit is judged.
        let done = AgentEvent {
            kind: "completed".to_owned(),
            ..limited(Some(window))
        };
        assert!(!fills_the_window(&done));
    }

    #[tokio::test]
    async fn a_run_that_fills_its_window_is_replaced_by_one_fresh_run_that_goes_on() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = limited_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-window\"\n[agent.007.env]\nMOCK_WINDOW_KEY = \"goes-on\"\n",
            1_000,
        );
        start_mission_one(&state).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            while state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .map(|mission| mission.state)
                != Some(MissionState::Queued)
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the Mission is queued for a fresh Run, not parked or failed");
        let first = run_hold(&state, "mission-1").unwrap();
        tokio::time::timeout(Duration::from_secs(60), async {
            while state.intake.run(&first.id).unwrap().unwrap().status != RunStatus::Ended {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the full Run is closed");
        let record = state.intake.run(&first.id).unwrap().unwrap();
        assert_eq!(
            record.result.unwrap().reason.as_deref(),
            Some(RunResult::WINDOW_FULL)
        );
        assert!(
            can_compact(&state, "mission-1"),
            "the next Run has not started over yet"
        );

        schedule_queued_once(&state).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            while run_hold(&state, "mission-1").is_none_or(|hold| hold.number != 2) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("a second Run starts");
        let second = run_hold(&state, "mission-1").unwrap();
        let record = state.intake.run(&second.id).unwrap().unwrap();
        assert_eq!(record.predecessor.as_deref(), Some(first.id.as_str()));
        assert!(
            !can_compact(&state, "mission-1"),
            "a second full window would not be given a third Run"
        );
    }
}
