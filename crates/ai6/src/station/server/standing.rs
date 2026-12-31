//! A standing Sleeper's runs: each window is a new run of the Sleeper's one Mission, and one
//! that resumes takes up the Run the last run left. A Sleeper's run that fails
//! says so on the timeline and the board, and a window that finds its order's run stalled
//! supersedes it.

use super::{DaemonState, is_terminal_state, run_hold};
use crate::TimelineDetailKey;
use crate::directorates::m::mission::{Mission, MissionState};
use crate::directorates::m::vetting::sleeper_of;
use crate::directorates::registry::bona_fides::Origin;
use crate::directorates::registry::outcome::MissionOutcome;
use crate::directorates::registry::runs::{RunRecord, RunResult, RunStatus, RunUpdate};
use crate::directorates::registry::sleepers::{window_label, window_of};
use crate::directorates::registry::store::{AuditRecord, Brief, recorded_window};
use crate::directorates::registry::timeline::TimelineEvent;
use crate::{AgentResume, AgentStart, RunId};

/// The reason the board gets with a Sleeper's failed run.
#[cfg(feature = "publisher")]
pub(super) const ORDER_FAILED_REASON: &str = "order-attempt-failed";

/// The reason on the Run record of a run a later window superseded.
const SUPERSEDED: &str = "superseded";

/// The window a standing Sleeper's run answers, and whether it resumes the last run.
pub(super) struct WindowRun {
    /// The window, as its label (`20261025T0300Z`).
    pub(super) window: String,
    /// Whether the Sleeper says `resume = true`.
    pub(super) resume: bool,
}

/// The standing Sleeper window the Mission's claimed brief answers, when the Registry kept a
/// Sleeper provenance for that brief; `None` for any other Mission.
pub(super) fn of(state: &DaemonState, mission_id: &str) -> Option<WindowRun> {
    let brief = state.intake.read_claimed(mission_id).ok()??;
    sleeper_of(&brief)?;
    let origin = brief.data.sleeper.as_ref()?;
    if !origin.standing {
        return None;
    }
    Some(WindowRun {
        window: window_of(&brief)?.to_owned(),
        resume: origin.resume,
    })
}

/// The Run a run that resumes takes up: the last run's, when that run ran on
/// `handler`, did not fail, and its provider gave it an ID, unless the provider `refused` it this
/// run. A failed run's Run may be why it failed, and resuming it could fail every
/// window alike. That it failed is read from its Run record, or `after_failure` from this
/// Station's book, which can say so first. Which it does goes on the timeline.
///
/// A Codex Run in remote-hands mode is never taken up: Codex hands a Theater's environment to a
/// thread only as it starts one, so a resumed thread would run its commands on the Station's
/// own host. It starts a new Run, given the history as a quoted replay (`remote_hands`).
pub(super) fn resume_from(
    state: &DaemonState,
    (operation, mission_id): (Option<&str>, &str),
    run: &WindowRun,
    earlier: Option<&RunRecord>,
    (handler, refused, after_failure): (&str, bool, bool),
    (grown, remote_hands): (Option<(u64, u64)>, bool),
) -> Option<RunId> {
    if !run.resume {
        return None;
    }
    let in_theater = remote_hands && handler == crate::directorates::section_00::ledger_seed::CODEX;
    let failed = after_failure
        || earlier
            .and_then(|record| record.result.as_ref())
            .is_some_and(|result| {
                result.state == MissionState::Failed || result.reason.as_deref() == Some(SUPERSEDED)
            });
    let filled = filled_window(earlier);
    let found = earlier
        .filter(|_| !refused && !failed && !filled && grown.is_none() && !in_theater)
        .filter(|record| {
            record
                .launch
                .as_ref()
                .is_some_and(|launch| launch.handler == handler)
        })
        .and_then(|record| record.provider_id.clone())
        .and_then(|id| RunId::try_new(id).ok());
    let (action, detail) = match &found {
        Some(id) => (
            "resumed",
            format!("the window resumes the last run's Run {}", id.as_str()),
        ),
        None => (
            "started",
            if refused {
                "the window starts a new Run: the last run's could not be resumed".to_owned()
            } else if failed {
                "the window starts a new Run: the last run failed, so its is not taken up"
                    .to_owned()
            } else if in_theater {
                "the window starts a new Run: a resumed Codex thread would run its commands on \
                 the Station, not the Theater, so it starts fresh with the history replayed"
                    .to_owned()
            } else if filled {
                "the window starts a new Run: the last run's conversation filled its model's \
                 context window, so it carries on in a fresh session with what it last did"
                    .to_owned()
            } else if let Some((size, limit)) = grown {
                format!(
                    "the window starts a new Run: the conversation has taken in {size} tokens, \
                     at or past {limit}, so it carries on in a fresh session with a summary"
                )
            } else {
                "the window starts a new Run: the last run left none its handler can resume"
                    .to_owned()
            },
        ),
    };
    if let Some(operation) = operation {
        let event = TimelineEvent::new("sleeper", action, operation, state.clock.now() as f64)
            .mission(mission_id)
            .detail(TimelineDetailKey::Window, run.window.clone())
            .detail(TimelineDetailKey::Detail, detail);
        let _ = state.intake.record_event(&event);
    }
    found
}

/// What a conversation that was cleared to make room is told first: what its last run did, and
/// then `task`.
pub(super) fn after_clear(why: &str, notes: &[String], task: &str) -> String {
    if notes.is_empty() {
        return format!(
            "Your earlier session {why} and was cleared to make room.

{task}"
        );
    }
    let lines: Vec<String> = notes.iter().map(|line| format!("- {line}")).collect();
    format!(
        "Your earlier session {why} and was cleared to make room, in this same session. What it          last did, oldest first:
{}

{task}",
        lines.join("
")
    )
}

/// Puts a conversation shortened in its running session on the timeline of `operation`, as the
/// step that did it.
pub(super) fn note_shortened(
    state: &DaemonState,
    (operation, mission_id): (Option<&str>, &str),
    kind: &str,
    step: super::compaction::Step,
    says: String,
    window: Option<&str>,
) {
    let Some(operation) = operation else {
        return;
    };
    let mut event = TimelineEvent::new(kind, step.word(), operation, state.clock.now() as f64)
        .mission(mission_id)
        .detail(TimelineDetailKey::Detail, says);
    if let Some(window) = window {
        event = event.detail(TimelineDetailKey::Window, window.to_owned());
    }
    let _ = state.intake.record_event(&event);
}

/// What a Run that was started from only part of its ledger is told when its conversation could
/// not be shortened first: it does that itself, with its brief.
const COMPACT_YOURSELF: &str = "You were started from the newest part of this Mission's earlier \
     conversation, and the rest did not fit. Compact your conversation before you go on.";

/// A Run started from only part of its ledger, with no brief yet, whose conversation `(size,
/// limit)` is shortened before it takes `task`: compacted, or cleared, in the session. When the
/// session can do neither, the Run is not failed and no resume is blamed: it is sent `task` with
/// a note to compact itself. Only a harness that is gone is an error.
pub(super) async fn shorten_seeded(
    state: &DaemonState,
    run: guatiao::library::Object<dyn coqui_acp_provider::AgentSession>,
    at: (Option<&str>, &str),
    (size, limit): (u64, u64),
    declared: crate::SessionCommands,
    task: String,
) -> Result<
    (
        guatiao::library::Object<dyn coqui_acp_provider::AgentSession>,
        Option<u64>,
    ),
    String,
> {
    let mode = state.station.limits().harness.compaction;
    let wait = state.station.limits().harness.compact_wait.get();
    let stopping = state.stopping.clone();
    let (operation, mission_id) = at;
    let worked = tokio::task::spawn_blocking(move || {
        let plan = super::compaction::Plan {
            declared: &declared,
            mode,
            size: Some(size),
            limit: Some(limit),
            pending_end: false,
            wait,
        };
        let send = |run: &guatiao::library::Object<dyn coqui_acp_provider::AgentSession>,
                    text: String| {
            run.send_message(coqui_acp_provider::AgentMessage { text })
        };
        match super::compaction::shorten(
            &*run,
            &plan,
            |_| {},
            || stopping.load(std::sync::atomic::Ordering::Acquire),
        ) {
            Ok(done) => {
                let text = if done.step == super::compaction::Step::Cleared {
                    format!(
                        "Your conversation was cleared to make room, so the history you started \
                         from is gone.\n\n{task}"
                    )
                } else {
                    task
                };
                match send(&run, text) {
                    Ok(()) => Ok((run, Ok(done))),
                    Err(error) => {
                        let _ = run.close();
                        Err(format!("the brief was not sent after compacting: {error}"))
                    }
                }
            }
            Err(refused) if refused.gone => {
                let _ = run.close();
                Err(refused.reasons.join("; "))
            }
            Err(refused) => match send(&run, format!("{COMPACT_YOURSELF}\n\n{task}")) {
                Ok(()) => Ok((run, Err(refused.reasons))),
                Err(error) => {
                    let _ = run.close();
                    Err(format!("the brief was not sent: {error}"))
                }
            },
        }
    })
    .await
    .map_err(|error| format!("the compaction worker failed: {error}"))??;
    let (run, outcome) = worked;
    let event = |action: &str, detail: String| {
        if let Some(operation) = operation {
            let event = TimelineEvent::new("ledger", action, operation, state.clock.now() as f64)
                .mission(mission_id)
                .detail(crate::TimelineDetailKey::Detail, detail);
            let _ = state.intake.record_event(&event);
        }
    };
    match outcome {
        Ok(done) => {
            event(done.step.word(), done.says());
            Ok((run, done.after))
        }
        Err(reasons) => {
            event(
                "carried_on",
                format!(
                    "the seeded history could not be shortened first ({}); the Run was told to \
                     compact itself",
                    reasons.join("; ")
                ),
            );
            Ok((run, None))
        }
    }
}

/// A window's resumed `run`, whose conversation `grown` past its size: compacted, or cleared, in
/// the session, and then sent `task`. The `Run`'s Mission is `at`. The tokens the conversation
/// held after, for the Run record. When the session can do neither it is closed and the reasons
/// come back, and the next try starts a fresh Run, as for a resume the provider refused.
pub(super) async fn shorten_resumed(
    state: &DaemonState,
    run: guatiao::library::Object<dyn coqui_acp_provider::AgentSession>,
    at: (Option<&str>, &str, &str),
    (size, limit): (u64, u64),
    declared: crate::SessionCommands,
    task: String,
    notes: Vec<String>,
) -> Result<
    (
        guatiao::library::Object<dyn coqui_acp_provider::AgentSession>,
        u64,
    ),
    String,
> {
    let mode = state.station.limits().harness.compaction;
    let wait = state.station.limits().harness.compact_wait.get();
    let stopping = state.stopping.clone();
    let (operation, mission_id, window) = at;
    let worked = tokio::task::spawn_blocking(move || {
        let plan = super::compaction::Plan {
            declared: &declared,
            mode,
            size: Some(size),
            limit: Some(limit),
            pending_end: false,
            wait,
        };
        let done = super::compaction::shorten(
            &*run,
            &plan,
            |_| {},
            || stopping.load(std::sync::atomic::Ordering::Acquire),
        );
        match done {
            Ok(done) => {
                let text = if done.step == super::compaction::Step::Cleared {
                    after_clear(&format!("reached {size} tokens"), &notes, &task)
                } else {
                    task
                };
                match run.send_message(coqui_acp_provider::AgentMessage { text }) {
                    Ok(()) => Ok((run, done)),
                    Err(error) => {
                        let _ = run.close();
                        Err(format!(
                            "the window's brief was not sent after {}: {error}",
                            done.step.word()
                        ))
                    }
                }
            }
            Err(refused) => {
                let _ = run.close();
                Err(refused.reasons.join("; "))
            }
        }
    })
    .await
    .map_err(|error| format!("the compaction worker failed: {error}"))?;
    match worked {
        Ok((run, done)) => {
            note_shortened(
                state,
                (operation, mission_id),
                "sleeper",
                done.step,
                done.says(),
                Some(window),
            );
            Ok((run, done.after.unwrap_or(0)))
        }
        Err(reason) => {
            note_shortened(
                state,
                (operation, mission_id),
                "sleeper",
                super::compaction::Step::Fresh,
                super::compaction::says(
                    super::compaction::Step::Fresh,
                    Some(size),
                    None,
                    std::slice::from_ref(&reason),
                ),
                Some(window),
            );
            Err(reason)
        }
    }
}

/// Whether the run before ended because its conversation filled its model's context window.
pub(super) fn filled_window(earlier: Option<&RunRecord>) -> bool {
    earlier
        .and_then(|record| record.result.as_ref())
        .is_some_and(|result| result.reason.as_deref() == Some(RunResult::WINDOW_FULL))
}

/// `start` as a resume of the Run `run_id`, the window's brief its message.
pub(super) fn resume_request(start: AgentStart, run_id: RunId) -> AgentResume {
    AgentResume {
        mission_id: start.mission_id,
        run_id,
        message: Some(start.prompt),
        working_directory: start.working_directory,
        clearance: start.clearance,
        environment: start.environment,
        model: start.model,
        effort: start.effort,
        max_cost_micro_usd: start.max_cost_micro_usd,
        project_settings: start.project_settings,
        project_mcp: start.project_mcp,
        answer_only: start.answer_only,
        assistant: start.assistant,
        initial_context: start.initial_context,
        overlays: start.overlays,
        loadout: start.loadout,
        web: start.web,
        cache_lifetime: start.cache_lifetime,
    }
}

/// Notes that the provider could not resume the Run this run would have taken up: the
/// scheduler's next try starts a new one, rather than asking again for what will not come back.
pub(super) fn resume_refused(state: &DaemonState, mission_id: &str, why: &str) {
    tracing::info!(error = %why, "Mission {mission_id:?} could not resume its last Run");
    if let Ok(mut missions) = state.missions.lock()
        && let Err(error) = missions.refuse_resume(mission_id, why)
    {
        tracing::warn!(
            ?error,
            "Mission {mission_id:?}: the refused resume is not recorded"
        );
    }
}

/// Puts a failed run of a Sleeper on the timeline, needing no one's approval: the order stands
/// and its next window fires, so nothing else would tell of it. A cancel is an operator's own doing.
pub(super) fn attempt_failed(state: &DaemonState, brief: &Brief, outcome: &MissionOutcome) {
    if matches!(outcome, MissionOutcome::Abandoned(_)) {
        return;
    }
    let (Some((operation, name)), Some(window)) = (sleeper_of(brief), window_of(brief)) else {
        return;
    };
    // The reason a harness gave may quote anything, so it stays off the timeline.
    let reason = if outcome
        .as_ended()
        .is_some_and(|ended| ended.reason_from_harness == Some(true))
    {
        "its harness reported a failure; its words are in the run's outcome"
    } else {
        outcome.reason().unwrap_or("no reason was recorded")
    };
    let limit = state.intake.limits().timeline.text_bytes.or_max();
    let mut kept = String::new();
    for character in reason.chars().filter(|character| !character.is_control()) {
        if kept.len() + character.len_utf8() > limit {
            break;
        }
        kept.push(character);
    }
    let mut event = TimelineEvent::new(
        "sleeper",
        "attempt-failed",
        operation,
        state.clock.now() as f64,
    )
    .station(state.station_id.clone())
    .mission(brief.key())
    .detail(TimelineDetailKey::Sleeper, name)
    .detail(TimelineDetailKey::Window, window.to_owned());
    if !kept.trim().is_empty() {
        event = event.detail(TimelineDetailKey::Reason, kept);
    }
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(
            "timeline event of Mission {:?} was not written: {error}",
            brief.key()
        );
    }
}

/// [`run_failed`] for a brief a recovered lease filed, when its Station was lost.
pub(super) fn recovered_failed(state: &DaemonState, key: &str) {
    if let Ok(Some(filed)) = state.intake.filed_brief(key) {
        // The Mission is failed, so no Run of it may go on reporting work or a retry.
        let reason = filed.outcome.as_ref().and_then(MissionOutcome::reason);
        fail_runs(state, &filed.brief.key(), None, reason.map(str::to_owned));
        if let Some(outcome) = &filed.outcome {
            attempt_failed(state, &filed.brief, outcome);
        }
    }
}

/// Ends the results of a Mission's closed Runs that still report work, because its window failed:
/// the window's latest `failed` with `reason`, the earlier ones `abandoned`. `run` is as for
/// [`settle_window`].
pub(super) fn fail_runs(
    state: &DaemonState,
    mission_id: &str,
    run: Option<&str>,
    reason: Option<String>,
) {
    let latest = RunResult::new(MissionState::Failed).reason(reason);
    settle_window(state, mission_id, run, &latest);
}

/// Gives the closed Runs of a Mission that still report work the results of a window that is
/// over: `latest` to the last Run of that window, `abandoned` to those before it. The window is
/// [`window_answered`]'s.
pub(super) fn settle_window(
    state: &DaemonState,
    mission_id: &str,
    run: Option<&str>,
    latest: &RunResult,
) {
    let settled = window_answered(state, mission_id, run).and_then(|window| {
        let earlier = RunResult::new(MissionState::Abandoned).reason(Some(SUPERSEDED.to_owned()));
        state
            .intake
            .settle_results(mission_id, window.as_deref(), latest, &earlier)
    });
    if let Err(error) = settled {
        tracing::warn!(%error, "Mission {mission_id:?}: its Run records were not settled");
    }
}

/// The window the closed Runs of a Mission are settled for, as they record it: the one `run`
/// answered, or without a Run the one the Mission's brief is for.
pub(super) fn window_answered(
    state: &DaemonState,
    mission_id: &str,
    run: Option<&str>,
) -> std::io::Result<Option<String>> {
    if let Some(run) = run
        && let Some(record) = state.intake.run(run)?
    {
        return Ok(record.window);
    }
    Ok(match state.intake.filed_brief(mission_id)? {
        Some(filed) => recorded_window(&filed.brief).map(str::to_owned),
        None => state
            .intake
            .latest_run(mission_id)?
            .and_then(|record| record.window),
    })
}

/// A run a later window takes the place of.
struct Stalled {
    mission_id: String,
    operation: String,
    /// The window the run answers.
    window: String,
    /// The window that supersedes it.
    next: String,
    why: String,
    /// Whether a stall of its Agent's was already counted for this run.
    counted: bool,
}

/// Why `mission`, a run held by this Station, cannot be expected to end by itself. The stall
/// bound is its Agent's `stall_timeout`, which is what makes it `stalled`. A Mission waiting for a
/// person, a provider's limit or an operator's release is not stalled, nor is one a re-attach may
/// still bring back.
fn why_stalled(state: &DaemonState, mission: &Mission) -> Option<String> {
    let id = mission.mission_id.as_str();
    let failed_retry = state
        .retry_after
        .lock()
        .ok()
        .is_some_and(|retries| retries.contains_key(id));
    match mission.state {
        MissionState::Stalled => Some("its Run stalled".to_owned()),
        MissionState::Queued => failed_retry.then(|| "it did not start".to_owned()),
        MissionState::Working | MissionState::Blocked => {
            let live = state
                .runs
                .lock()
                .ok()
                .is_none_or(|runs| runs.contains_key(id))
                || state
                    .starting
                    .lock()
                    .ok()
                    .is_none_or(|starting| starting.contains(id));
            let reattaching = state
                .startup_recovery
                .lock()
                .ok()
                .is_none_or(|pending| pending.contains(id))
                && !failed_retry;
            (!live && !reattaching && mission.blocked_reason.is_none())
                .then(|| format!("no live Run on Station {}", state.station_id))
        }
        _ => None,
    }
}

/// The runs in this Station's book whose order's next window has come while they cannot end.
fn stalled_mission_runs(state: &DaemonState) -> Vec<Stalled> {
    let book: Vec<Mission> = state
        .missions
        .lock()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| {
                    !is_terminal_state(mission.state)
                        && mission
                            .provenance
                            .as_ref()
                            .is_some_and(|provenance| provenance.origin == Origin::Sleeper)
                })
                .collect()
        })
        .unwrap_or_default();
    let limits = &state.intake.limits().sleepers;
    let now = state.clock.now();
    book.iter()
        .filter_map(|mission| {
            let stalled = why_stalled(state, mission);
            let id = mission.mission_id.as_str();
            if super::decision_pause(state, mission.operation_id.as_deref(), id).is_some() {
                return None;
            }
            let brief = state.intake.read_claimed(id).ok()??;
            let (operation, name) = sleeper_of(&brief)?;
            let run = of(state, id)?;
            let lease = state.intake.lease(id).ok()??;
            if lease.station() != state.station_id {
                return None;
            }
            let sleeper = state
                .roster
                .operation(&operation)
                .ok()?
                .sleepers
                .get(&name)?;
            let approval = state
                .intake
                .sleeper_authorization(&operation, &name)
                .ok()??;
            if approval.fingerprint != sleeper.fingerprint() {
                return None;
            }
            // An operator who ran the order now over its running Run: not the Agent's fault.
            if let Some(request) = approval
                .fire_request
                .as_ref()
                .filter(|request| request.supersede)
            {
                return Some(Stalled {
                    mission_id: id.to_owned(),
                    operation,
                    window: run.window,
                    next: request.label.clone(),
                    why: format!("{} ran it now", request.by),
                    counted: true,
                });
            }
            let why = stalled?;
            let since = approval.mark.map_or(approval.at, |mark| mark.since);
            let next = window_label(sleeper.due_window(now, since, limits)?);
            (next > run.window).then(|| Stalled {
                mission_id: id.to_owned(),
                operation,
                window: run.window,
                next,
                why,
                counted: mission.state == MissionState::Stalled,
            })
        })
        .collect()
}

/// Settles each run in this Station's book whose order's next window finds it stalled: it fails
/// with that reason, audited, its harness stopped, and the next intake pass files its brief, which
/// lets the window fire as the next run. Without this the order waits for a person.
pub(super) async fn supersede_stalled(state: &DaemonState) {
    let reading = state.clone();
    let stalled = tokio::task::spawn_blocking(move || stalled_mission_runs(&reading))
        .await
        .unwrap_or_default();
    for attempt in stalled {
        supersede(state, attempt).await;
    }
}

async fn supersede(state: &DaemonState, attempt: Stalled) {
    let id = attempt.mission_id.as_str();
    let reason = format!("superseded by window {}: {}", attempt.next, attempt.why);
    let hold = run_hold(state, id);
    let failed = state
        .missions
        .lock()
        .is_ok_and(|mut missions| missions.fail_for(id, &reason).is_ok());
    if !failed {
        return;
    }
    tracing::info!("Mission {id:?}: {reason}");
    if let Ok(mut retries) = state.retry_after.lock() {
        retries.remove(id);
    }
    if let Ok(mut pending) = state.startup_recovery.lock() {
        pending.remove(id);
    }
    super::recovery::reattached(state, id);
    if let Some(hold) = &hold {
        // Not the Agent's failure: what stopped it is a stall already counted, or the Station.
        let update = RunUpdate::default()
            .result(RunResult::new(MissionState::Abandoned).reason(Some(SUPERSEDED.to_owned())))
            .status(RunStatus::Ended);
        if let Err(error) = state
            .intake
            .update_run(&hold.id, &state.station_id, hold.fence, update)
        {
            tracing::warn!("Run record {:?} not updated: {error}", hold.id);
        }
        if !attempt.counted {
            super::agents::count_lost(state, id, hold.number);
        }
    }
    super::publish_lifecycle(state, id, MissionState::Failed);
    let at = state.clock.now() as f64;
    let record = AuditRecord {
        id: format!("sleeper-superseded-{}", uuid::Uuid::new_v4().simple()),
        actor: "m".to_owned(),
        action: "sleeper.superseded".to_owned(),
        operation: attempt.operation.clone(),
        resource: None,
        target: format!("{id} {}", attempt.window),
        at,
    };
    if let Err(error) = state.intake.record_audit(&record) {
        tracing::error!(%error, "the supersede of Mission {id:?} was not audited");
    }
    let event = TimelineEvent::new("sleeper", "superseded", &attempt.operation, at)
        .station(state.station_id.clone())
        .mission(id)
        .detail(TimelineDetailKey::Window, attempt.window.clone())
        .detail(TimelineDetailKey::By, attempt.next.clone())
        .detail(TimelineDetailKey::Why, attempt.why.clone());
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "timeline event of Mission {id:?} was not written");
    }
    if super::finalize_mission_resources(state, id, true, false)
        .await
        .is_err()
    {
        tracing::info!("Mission {id:?}: the superseded attempt's resources were not released");
    }
}

#[cfg(test)]
pub(super) mod testing {
    use std::collections::BTreeSet;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::directorates::m::identity::RunId;
    use crate::directorates::q::terminal::AgentTerminal;
    use crate::directorates::section_00::agent::{
        AgentHandler, AgentHandlerOffers, AgentResume, AgentStart,
    };
    use crate::guatiao::library::{Object, ProviderError};
    use crate::guatiao::{Provider, Status};
    use coqui_acp_provider::{AgentEvent, AgentSession};

    use super::super::tests::MockRun;

    /// Each resume the handler was asked for, as (Mission, Run).
    pub(in crate::station::server) static RESUMED: Mutex<Vec<(String, String)>> =
        Mutex::new(Vec::new());
    static STARTS: AtomicUsize = AtomicUsize::new(0);
    /// The brief context of each start or resume, as (Mission, context), in the order they came.
    pub(in crate::station::server) static BRIEFS: Mutex<Vec<(String, Vec<String>)>> =
        Mutex::new(Vec::new());
    /// The Missions whose first run has gone the way its prompt asks.
    static FIRST_DONE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

    fn event(kind: &str, text: &str) -> AgentEvent {
        AgentEvent {
            kind: kind.to_owned(),
            text: Some(text.to_owned()),
            data: None,
            limit: None,
            report: None,
            tools: Vec::new(),
        }
    }

    /// A harness that resumes by provider ID, as Claude Code does: each start is a new
    /// Run and each turn completes the Mission. A word in the prompt changes that:
    /// `first-run-fails`, `first-run-stalls` and `first-run-blocks` for a Mission's
    /// first start, `resume-refused` and `resume-dead` for every resume.
    #[derive(Default, Provider)]
    #[provider(
        AgentHandler,
        id = "mock-standing",
        name = "Mock Standing",
        crate = crate::guatiao
    )]
    pub(in crate::station::server) struct MockStandingHandler;

    impl AgentHandler for MockStandingHandler {
        fn start(
            &self,
            request: AgentStart,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let started = STARTS.fetch_add(1, Ordering::Relaxed);
            BRIEFS.lock().unwrap().push((
                request.mission_id.as_str().to_owned(),
                request.initial_context.clone(),
            ));
            let run = RunId::try_new(format!("provider-standing-{started}")).map_err(|error| {
                ProviderError::new(Status::GUATIAO_ERR_INTERNAL, &error.to_string())
            })?;
            let first = FIRST_DONE
                .lock()
                .unwrap()
                .insert(request.mission_id.as_str().to_owned());
            let asked = |word: &str| first && request.prompt.contains(word);
            let run = if asked("first-attempt-fails") {
                MockRun::with_event(run, event("failed", "the model refused the turn"))
            } else if asked("first-attempt-stalls") {
                MockRun::new(run, "stalled")
            } else if asked("first-attempt-blocks") {
                MockRun::new(run, "blocked")
            } else {
                MockRun::new(run, "completed")
            };
            Ok(run.into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            RESUMED.lock().unwrap().push((
                request.mission_id.as_str().to_owned(),
                request.run_id.as_str().to_owned(),
            ));
            BRIEFS.lock().unwrap().push((
                request.mission_id.as_str().to_owned(),
                request.initial_context.clone(),
            ));
            let message = request.message.as_deref().unwrap_or_default();
            if message.contains("resume-refused") {
                return Err(ProviderError::new(
                    Status::GUATIAO_ERR_INTERNAL,
                    "no conversation found",
                ));
            }
            let run = if message.contains("resume-dead") {
                MockRun::with_event(request.run_id, event("failed", "no conversation found"))
            } else {
                MockRun::new(request.run_id, "completed")
            };
            Ok(run.into_object())
        }
    }

    impl AgentHandlerOffers for MockStandingHandler {}
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::tests::{test_state, wait_for_done, wait_for_state};
    use super::super::{publish_station_check_in, schedule_intake_once, schedule_queued_once};
    use super::*;
    use crate::directorates::m::mission::MissionState;
    use crate::directorates::registry::mission_ids::MissionEntry;
    use crate::station::sources::fire_due_sleepers;
    use coqui_acp_provider::AgentSession;

    /// 2026-10-25T03:00:00Z, a window of the `0 3 * * *` Sleeper below.
    const FIRST: i64 = 1_792_897_200;
    const DAY: i64 = 86_400;

    /// A Station whose Operation `G` has the authorized standing Sleeper `nightly`.
    fn standing_state(root: &std::path::Path, resume: bool) -> DaemonState {
        order_state(root, "Tidy the tree.", resume)
    }

    /// [`standing_state`], the Sleeper's prompt saying how [`testing::MockStandingHandler`] goes.
    fn order_state(root: &std::path::Path, prompt: &str, resume: bool) -> DaemonState {
        equipped_state(root, prompt, resume, "[]")
    }

    /// [`order_state`], whose Sleeper names `loadouts`, a TOML list.
    fn equipped_state(
        root: &std::path::Path,
        prompt: &str,
        resume: bool,
        loadouts: &str,
    ) -> DaemonState {
        let mut state = test_state(
            root,
            &format!(
                "[operation.G.sleepers.nightly]\nschedule = \"0 3 * * *\"\ntitle = \"Tidy\"\n\
                 prompt = \"{prompt}\"\nagent = \"007\"\nstanding = true\nresume = {resume}\n\
                 loadouts = {loadouts}\n"
            ),
            "[agent.007]\nhandler = \"mock-standing\"\n",
        );
        // Only the Sleeper's Mission, on a Station that has checked in as placement reads it.
        state.missions = std::sync::Arc::new(std::sync::Mutex::new(Default::default()));
        publish_station_check_in(&state);
        let sleeper = state.roster.operation("G").unwrap().sleepers["nightly"].clone();
        state
            .intake
            .authorize_sleeper("G", "nightly", &sleeper, "operator", FIRST - DAY)
            .unwrap();
        state
    }

    /// The standing Mission's UID.
    fn standing_mission(state: &DaemonState) -> String {
        state
            .intake
            .entered_mission_id(&MissionEntry::standing("G", "nightly"))
            .unwrap()
            .expect("the standing Mission entered")
    }

    /// Runs the queued run of the standing Mission to its end and files it.
    async fn run_attempt(state: &DaemonState) -> String {
        assert!(schedule_intake_once(state));
        let mission = standing_mission(state);
        schedule_queued_once(state).await;
        wait_for_done(state, &mission).await;
        schedule_intake_once(state);
        assert_eq!(
            state.intake.filed_brief(&mission).unwrap().unwrap().state,
            crate::BriefState::Done
        );
        mission
    }

    /// Fires the window at `window` and runs its run to its end; the standing Mission.
    async fn run_window(state: &DaemonState, window: i64, warned: &mut BTreeSet<String>) -> String {
        let none = Default::default();
        let catalog = state.station.credentials.catalog().unwrap_or(&none);
        let fired = crate::station::sources::fire_due_sleepers_with(
            state.intake.as_ref(),
            (&state.roster, catalog),
            "test",
            window + 60,
            warned,
        );
        assert_eq!(fired, 1, "window {}", window_label(window));
        run_attempt(state).await
    }

    fn runs(state: &DaemonState, mission: &str) -> Vec<RunRecord> {
        let mut runs: Vec<RunRecord> = state
            .intake
            .runs()
            .unwrap()
            .into_iter()
            .filter(|record| record.mission_id == mission)
            .collect();
        runs.sort_by_key(|record| record.number);
        runs
    }

    #[tokio::test]
    async fn three_windows_are_runs_of_one_mission_and_an_overlapping_one_is_skipped() {
        let root = tempfile::tempdir().unwrap();
        let state = standing_state(root.path(), false);
        let mut warned = BTreeSet::new();
        let fire = |now: i64, warned: &mut BTreeSet<String>| {
            fire_due_sleepers(state.intake.as_ref(), &state.roster, "test", now, warned)
        };

        assert_eq!(fire(FIRST + 60, &mut warned), 1);
        assert_eq!(
            fire(FIRST + DAY + 60, &mut warned),
            0,
            "the next window comes while the first run is queued"
        );
        let skipped = format!("skipped/G/nightly/{}", window_label(FIRST + DAY));
        assert!(warned.contains(&skipped), "{warned:?}");
        let mission = run_attempt(&state).await;

        for window in [FIRST + DAY, FIRST + 2 * DAY] {
            assert_eq!(run_window(&state, window, &mut warned).await, mission);
        }
        let runs = runs(&state, &mission);
        let labels = [FIRST, FIRST + DAY, FIRST + 2 * DAY].map(window_label);
        assert_eq!(
            runs.iter()
                .map(|run| (run.number, run.handle.as_deref(), run.window.as_deref()))
                .collect::<Vec<_>>(),
            [
                (1, Some("G-nightly-1.1"), Some(labels[0].as_str())),
                (2, Some("G-nightly-1.2"), Some(labels[1].as_str())),
                (3, Some("G-nightly-1.3"), Some(labels[2].as_str())),
            ]
        );
        assert_eq!(runs[1].predecessor.as_deref(), Some(runs[0].id.as_str()));
        assert!(
            testing::RESUMED
                .lock()
                .unwrap()
                .iter()
                .all(|(resumed, _)| *resumed != mission),
            "without resume each run starts a new Run"
        );
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .list()
                .iter()
                .filter(|listed| listed.handle.as_deref() == Some("G-nightly-1"))
                .count(),
            1,
            "one standing Mission on the board"
        );
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// A window whose kept safe house is refused starts in a fresh one, and its Run's record quotes
    /// the refusal to `[safehouses] rollover_reason_chars`.
    #[tokio::test]
    async fn a_windows_rollover_quotes_the_refusal_to_the_safehouses_setting() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(
            root.path(),
            "workspace = { provider = \"mock-safehouse\" }\n\
             [operation.G.sleepers.nightly]\nschedule = \"0 3 * * *\"\ntitle = \"Tidy\"\n\
             prompt = \"Tidy the tree.\"\nagent = \"007\"\nstanding = true\n",
            "[agent.007]\nhandler = \"mock-standing\"\n",
        );
        state.missions = std::sync::Arc::new(std::sync::Mutex::new(Default::default()));
        state.station = super::super::StationConfig::builder()
            .terminal("mock-terminal")
            .state_dir(root.path().join("state"))
            .build();
        publish_station_check_in(&state);
        let sleeper = state.roster.operation("G").unwrap().sleepers["nightly"].clone();
        state
            .intake
            .authorize_sleeper("G", "nightly", &sleeper, "operator", FIRST - DAY)
            .unwrap();
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;

        let refusal = "No such file or directory";
        for (window, chars) in [
            (FIRST + DAY, crate::bounds::Limit::at(240)),
            (FIRST + 2 * DAY, crate::bounds::Limit::at(7)),
        ] {
            let mut limits = state.station.limits().clone();
            limits.safehouses.rollover_reason_chars = chars;
            state.station = state.station.clone().into_builder().limits(limits).build();
            state
                .missions
                .lock()
                .unwrap()
                .set_safe_house(
                    &mission,
                    crate::directorates::q::safehouse::SafeHouseReport {
                        path: root.path().join("vanished").to_string_lossy().into_owned(),
                        branch: None,
                        base: None,
                        kept: true,
                        changes: Vec::new(),
                    },
                )
                .unwrap();
            run_window(&state, window, &mut warned).await;
            let mut run = runs(&state, &mission).pop().unwrap();
            let rolled = run
                .starts
                .pop()
                .and_then(|start| start.workspace)
                .and_then(|notes| notes.rolled_over)
                .expect("the Run says it moved");
            let whole = rolled.reason.chars().count() as u64 + rolled.truncated;
            assert!(whole >= refusal.len() as u64, "{rolled:?}");
            assert_eq!(
                rolled.reason.chars().count() as u64,
                whole.min(chars.or_max() as u64),
                "{rolled:?}"
            );
        }
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Each window's brief carries the Cables sent to the Agent since the last one, once.
    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_windows_brief_carries_the_cables_sent_since_the_last_window() {
        use crate::directorates::registry::cables::{
            CablePrincipal, CableScope, CableSendRequest, CableState, CableTarget,
        };

        let root = tempfile::tempdir().unwrap();
        let mut state = standing_state(root.path(), false);
        super::super::cable_wake_tests::open_cables(&mut state);
        let mut warned = BTreeSet::new();
        let sender = CablePrincipal::try_new(
            "008".to_owned(),
            "G".to_owned(),
            None,
            "test".to_owned(),
            None,
            None,
        )
        .unwrap();
        let send = |body: &str| {
            state
                .cables
                .send(
                    &sender,
                    CableSendRequest::new(
                        CableTarget::try_new(CableScope::Agent, Some("007".to_owned())).unwrap(),
                        body.to_owned(),
                        format!("key-{body}"),
                    ),
                )
                .unwrap()
                .id()
                .to_owned()
        };
        let before = send("sent before the first window");
        let mission = {
            assert_eq!(
                fire_due_sleepers(
                    state.intake.as_ref(),
                    &state.roster,
                    "test",
                    FIRST + 60,
                    &mut warned
                ),
                1
            );
            run_attempt(&state).await
        };
        let between = send("sent between the windows");
        run_window(&state, FIRST + DAY, &mut warned).await;

        let briefs: Vec<String> = testing::BRIEFS
            .lock()
            .unwrap()
            .iter()
            .filter(|(of, _)| *of == mission)
            .map(|(_, context)| {
                context.join(
                    "
",
                )
            })
            .collect();
        assert_eq!(briefs.len(), 2, "{briefs:?}");
        assert!(briefs[0].contains("sent before the first window"));
        assert!(!briefs[0].contains("sent between the windows"));
        assert!(briefs[1].contains("sent between the windows"));
        assert!(
            !briefs[1].contains("sent before the first window"),
            "a Cable is in one brief"
        );
        for cable in [before, between] {
            let held = state.intake.get_cable(&cable).unwrap().unwrap();
            assert_eq!(held.recipients()[0].state(), CableState::Delivered);
        }
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .list()
                .iter()
                .filter(|listed| listed.handle.as_deref() == Some("G-nightly-1"))
                .count(),
            1,
            "the Cables made no Mission: one standing Mission on the board"
        );
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// A window whose verdict settles it files its brief at once, so the claim is not left to
    /// lapse and be claimed again: nothing runs twice.
    #[tokio::test]
    async fn the_same_brief_claimed_again_after_a_lapse_is_filed_and_not_run_again() {
        let root = tempfile::tempdir().unwrap();
        let state = standing_state(root.path(), false);
        let mut warned = BTreeSet::new();
        fire_due_sleepers(
            state.intake.as_ref(),
            &state.roster,
            "test",
            FIRST + 60,
            &mut warned,
        );
        assert!(schedule_intake_once(&state));
        let mission = standing_mission(&state);
        schedule_queued_once(&state).await;
        wait_for_done(&state, &mission).await;

        assert_eq!(
            state.intake.filed_brief(&mission).unwrap().unwrap().state,
            crate::BriefState::Done,
            "the settled window's claim is filed, not left to lapse"
        );
        assert!(state.intake.expired().unwrap().is_empty());
        schedule_intake_once(&state);
        schedule_queued_once(&state).await;
        assert_eq!(runs(&state, &mission).len(), 1, "it ran once");
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }

    #[tokio::test]
    async fn a_resuming_window_takes_up_the_last_runs_provider_id() {
        let root = tempfile::tempdir().unwrap();
        let state = standing_state(root.path(), true);
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;
        assert_eq!(run_window(&state, FIRST + DAY, &mut warned).await, mission);
        let runs = runs(&state, &mission);
        assert_eq!(runs.len(), 2);
        let first = runs[0].provider_id.clone().expect("a Run");
        assert_eq!(runs[1].provider_id.as_deref(), Some(first.as_str()));
        assert_eq!(
            testing::RESUMED
                .lock()
                .unwrap()
                .iter()
                .filter(|(resumed, _)| *resumed == mission)
                .map(|(_, run)| run.clone())
                .collect::<Vec<_>>(),
            [first]
        );
        let said: Vec<String> = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "sleeper" && event.mission.as_deref() == Some(&mission))
            .map(|event| event.action)
            .collect();
        assert_eq!(said, ["started", "resumed"]);
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Fires what is due at `now`.
    fn fire_at(state: &DaemonState, now: i64, warned: &mut BTreeSet<String>) -> usize {
        fire_due_sleepers(state.intake.as_ref(), &state.roster, "test", now, warned)
    }

    /// The Sleeper events named `action` on the timeline.
    fn told(state: &DaemonState, action: &str) -> Vec<TimelineEvent> {
        state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "sleeper" && event.action == action)
            .collect()
    }

    fn stop(state: &DaemonState) {
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// The Station's clock stands at `now`.
    fn at(state: &mut DaemonState, now: i64) {
        state.clock = super::super::Clock(std::sync::Arc::new(move || now));
    }

    #[tokio::test]
    async fn a_failed_run_leaves_the_order_standing_and_says_why() {
        let root = tempfile::tempdir().unwrap();
        let state = order_state(root.path(), "first-attempt-fails the tree.", false);
        let mut warned = BTreeSet::new();
        assert_eq!(fire_at(&state, FIRST + 60, &mut warned), 1);
        assert!(schedule_intake_once(&state));
        let mission = standing_mission(&state);
        schedule_queued_once(&state).await;
        wait_for_state(&state, &mission, MissionState::Failed).await;
        schedule_intake_once(&state);

        let filed = state.intake.filed_brief(&mission).unwrap().unwrap();
        assert_eq!(filed.state, crate::BriefState::Failed);
        let outcome = filed.outcome.unwrap();
        assert_eq!(outcome.reason(), Some("the model refused the turn"));

        #[cfg(feature = "publisher")]
        {
            let reason = super::super::order_reason(&state, &mission);
            assert_eq!(reason, Some(ORDER_FAILED_REASON));
            assert!(ai6_diptel::valid_reason(ORDER_FAILED_REASON));
            assert_eq!(
                super::super::order_reason(&state, "mission-nobody"),
                None,
                "nothing else is told as an order"
            );
        }
        let alerts = told(&state, "attempt-failed");
        assert_eq!(alerts.len(), 1, "one alert for the run");
        assert_eq!(alerts[0].mission.as_deref(), Some(mission.as_str()));
        assert_eq!(alerts[0].detail[TimelineDetailKey::Sleeper], "nightly");
        assert_eq!(
            alerts[0].detail[TimelineDetailKey::Window],
            window_label(FIRST)
        );
        assert!(
            !alerts[0].detail[TimelineDetailKey::Reason].contains("the model refused"),
            "the timeline keeps what a harness says out: {:?}",
            alerts[0].detail
        );
        assert!(
            state
                .intake
                .audit_records()
                .unwrap()
                .iter()
                .all(|record| !record.action.starts_with("green_ink")),
            "no green ink is asked for"
        );

        assert_eq!(
            run_window(&state, FIRST + DAY, &mut warned).await,
            mission,
            "the next window fires as the next run"
        );
        let runs = runs(&state, &mission);
        assert_eq!(
            runs.iter().map(|run| run.number).collect::<Vec<_>>(),
            [1, 2]
        );
        stop(&state);
    }

    /// A cancelled run is an operator's own doing, and asks for no alert.
    #[test]
    fn a_cancelled_run_raises_no_alert() {
        let root = tempfile::tempdir().unwrap();
        let state = standing_state(root.path(), false);
        let sleeper = state.roster.operation("G").unwrap().sleepers["nightly"].clone();
        let brief =
            crate::directorates::registry::sleepers::sleeper_brief("G", "nightly", &sleeper, FIRST);
        attempt_failed(
            &state,
            &brief,
            &crate::MissionOutcome::Abandoned(crate::Ended {
                reason: Some("cancelled".to_owned()),
                ..crate::Ended::default()
            }),
        );
        assert!(told(&state, "attempt-failed").is_empty());
    }

    /// A provider that refuses the resume leaves the run to start a new Run, and the
    /// order does not sit in the start's retries.
    #[tokio::test]
    async fn a_resume_the_provider_refuses_falls_back_to_a_new_run_and_says_so() {
        let root = tempfile::tempdir().unwrap();
        let state = order_state(root.path(), "resume-refused the tree.", true);
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;

        assert_eq!(fire_at(&state, FIRST + DAY + 60, &mut warned), 1);
        assert!(schedule_intake_once(&state));
        schedule_queued_once(&state).await;
        state.retry_after.lock().unwrap().clear();
        schedule_queued_once(&state).await;
        assert_ne!(
            super::super::tests::mission_state(&state, &mission).state,
            MissionState::Queued,
            "the run must not keep asking for a Run that cannot resume"
        );
        wait_for_done(&state, &mission).await;
        schedule_intake_once(&state);

        let runs = runs(&state, &mission);
        assert_eq!(
            runs.iter().map(|run| run.number).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_ne!(runs[0].provider_id, runs[1].provider_id);
        let said: Vec<(String, String)> = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "sleeper" && event.mission.as_deref() == Some(&mission))
            .map(|event| {
                (
                    event.action,
                    event.detail[TimelineDetailKey::Detail].clone(),
                )
            })
            .collect();
        assert_eq!(
            said.iter()
                .map(|(action, _)| action.as_str())
                .collect::<Vec<_>>(),
            ["started", "resumed", "started"]
        );
        assert!(said[2].1.contains("could not be resumed"), "{said:?}");
        stop(&state);
    }

    /// The book says a run failed before its Run record does: the record's result is
    /// written after the Mission's state, so a start in between still reads the run as done.
    #[tokio::test]
    async fn a_failure_the_book_holds_keeps_the_next_window_off_its_run() {
        let root = tempfile::tempdir().unwrap();
        let state = order_state(root.path(), "Tidy the tree.", true);
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;
        // Its result may not be written yet; its Run is, from when it opened.
        let done = runs(&state, &mission).remove(0);
        let run = WindowRun {
            window: window_label(FIRST + DAY),
            resume: true,
        };
        let handler = "mock-standing";
        let at = (Some("G"), mission.as_str());
        assert_eq!(
            resume_from(
                &state,
                at,
                &run,
                Some(&done),
                (handler, false, false),
                (None, false)
            ),
            done.provider_id
                .clone()
                .map(|id| RunId::try_new(id).unwrap())
        );
        assert_eq!(
            resume_from(
                &state,
                at,
                &run,
                Some(&done),
                (handler, false, true),
                (None, false)
            ),
            None
        );
        let said = told(&state, "started");
        assert!(
            said.last().unwrap().detail[TimelineDetailKey::Detail].contains("the last run failed"),
            "{said:?}"
        );
        stop(&state);
    }

    /// A Run seeded with only part of its ledger whose conversation cannot be shortened carries
    /// on with its brief and a note, and no resume is blamed for it.
    #[tokio::test]
    async fn a_seeded_run_that_cannot_be_compacted_is_told_to_compact_itself_not_failed() {
        let root = tempfile::tempdir().unwrap();
        let state = order_state(root.path(), "Tidy the tree.", true);
        let run = super::super::tests::MockRun::new(RunId::try_new("seeded-1").unwrap(), "blocked")
            .into_object();
        let shortened = shorten_seeded(
            &state,
            run,
            (Some("G"), "seeded-mission"),
            (1_000, 500),
            crate::SessionCommands::none(),
            "the brief".to_owned(),
        )
        .await;
        let (_, left) = shortened.expect("not a failure");
        assert_eq!(left, None);
        let sent: Vec<String> = super::super::tests::RECORDED_MESSAGES
            .lock()
            .unwrap()
            .iter()
            .filter(|(run, _)| run == "seeded-1")
            .map(|(_, text)| text.clone())
            .collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(
            sent[0].contains("Compact your conversation") && sent[0].ends_with("the brief"),
            "{sent:?}"
        );
        let said: Vec<_> = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "ledger" && event.action == "carried_on")
            .collect();
        assert_eq!(said.len(), 1);
        assert!(
            !said[0].detail[crate::TimelineDetailKey::Detail].contains("could not be resumed"),
            "{said:?}"
        );
        assert!(
            state
                .missions
                .lock()
                .unwrap()
                .get("seeded-mission")
                .is_none_or(|mission| mission.resume_refused.is_none()),
            "a start that resumed nothing refuses no resume"
        );
        stop(&state);
    }

    /// Codex is told a Theater's environment only as a thread starts, so a resumed thread would
    /// run its commands on the Station: a remote-hands Codex Run is never taken up.
    #[tokio::test]
    async fn a_remote_hands_codex_run_is_not_resumed_by_the_next_window() {
        let root = tempfile::tempdir().unwrap();
        let state = order_state(root.path(), "Tidy the tree.", true);
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;
        let mut done = runs(&state, &mission).remove(0);
        done.launch.as_mut().unwrap().handler = "codex".to_owned();
        let run = WindowRun {
            window: window_label(FIRST + DAY),
            resume: true,
        };
        let at = (Some("G"), mission.as_str());
        let taken = |remote_hands: bool| {
            resume_from(
                &state,
                at,
                &run,
                Some(&done),
                ("codex", false, false),
                (None, remote_hands),
            )
        };
        assert!(
            taken(false).is_some(),
            "on the Station's own host it resumes"
        );
        assert_eq!(taken(true), None);
        let said = told(&state, "started");
        assert!(
            said.last().unwrap().detail[crate::TimelineDetailKey::Detail]
                .contains("on the Station"),
            "{said:?}"
        );
        stop(&state);
    }

    /// A conversation that has taken in as much as the Station allows is not resumed: the window
    /// starts a fresh Run, and the timeline says why.
    #[tokio::test]
    async fn a_conversation_past_its_size_is_not_resumed_by_the_next_window() {
        let root = tempfile::tempdir().unwrap();
        let state = order_state(root.path(), "Tidy the tree.", true);
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;
        let done = runs(&state, &mission).remove(0);
        let spent = crate::directorates::medical::usage::UsageTotals {
            input: 700,
            output: 300,
            cache_read: 9_000,
            cache_write: 0,
            cost_micro_usd: 0,
        };
        state
            .intake
            .record_usage(Some("G"), &mission, &done.id, &spent, FIRST)
            .unwrap();
        let size = super::super::compaction::chain_tokens(&state, Some("G"), &mission, &done);
        assert_eq!(size, 1_000, "cache reads are not counted again");
        let run = WindowRun {
            window: window_label(FIRST + DAY),
            resume: true,
        };
        let at = (Some("G"), mission.as_str());
        let handler = "mock-standing";
        assert_eq!(
            resume_from(
                &state,
                at,
                &run,
                Some(&done),
                (handler, false, false),
                (Some((size, 1_000)), false)
            ),
            None
        );
        let said = told(&state, "started");
        let detail = &said.last().unwrap().detail[TimelineDetailKey::Detail];
        assert!(detail.contains("1000 tokens, at or past 1000"), "{detail}");
        stop(&state);
    }

    /// A harness can take the resume and then fail on it, each window alike; only a new Run
    /// gets the order out of that.
    #[tokio::test]
    async fn a_run_whose_run_failed_is_not_resumed_by_the_next_window() {
        let root = tempfile::tempdir().unwrap();
        let state = order_state(root.path(), "resume-dead the tree.", true);
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;

        assert_eq!(fire_at(&state, FIRST + DAY + 60, &mut warned), 1);
        assert!(schedule_intake_once(&state));
        schedule_queued_once(&state).await;
        wait_for_state(&state, &mission, MissionState::Failed).await;
        schedule_intake_once(&state);
        let filed = state.intake.filed_brief(&mission).unwrap().unwrap();
        assert_eq!(
            filed.outcome.unwrap().reason(),
            Some("no conversation found"),
            "the run's outcome carries the reason"
        );

        assert_eq!(
            run_window(&state, FIRST + 2 * DAY, &mut warned).await,
            mission,
            "the third window runs on a new Run"
        );
        let runs = runs(&state, &mission);
        assert_eq!(runs.len(), 3);
        assert_ne!(runs[2].provider_id, runs[0].provider_id);
        stop(&state);
    }

    #[tokio::test]
    async fn a_window_supersedes_a_stalled_run_and_runs_as_the_next_run() {
        let root = tempfile::tempdir().unwrap();
        let mut state = order_state(root.path(), "first-attempt-stalls the tree.", false);
        let mut warned = BTreeSet::new();
        at(&mut state, FIRST + 60);
        assert_eq!(fire_at(&state, FIRST + 60, &mut warned), 1);
        assert!(schedule_intake_once(&state));
        let mission = standing_mission(&state);
        schedule_queued_once(&state).await;
        wait_for_state(&state, &mission, MissionState::Stalled).await;

        // Its own window has not passed: it is left alone.
        supersede_stalled(&state).await;
        assert_eq!(
            super::super::tests::mission_state(&state, &mission).state,
            MissionState::Stalled
        );

        at(&mut state, FIRST + DAY + 60);
        assert_eq!(fire_at(&state, FIRST + DAY + 60, &mut warned), 0);
        supersede_stalled(&state).await;
        let superseded = super::super::tests::mission_state(&state, &mission);
        assert_eq!(superseded.state, MissionState::Failed);
        let reason = superseded.failure.unwrap();
        assert!(
            reason.contains(&window_label(FIRST + DAY)) && reason.contains("stalled"),
            "{reason}"
        );
        assert!(
            !state.runs.lock().unwrap().contains_key(&mission),
            "its harness is stopped"
        );
        schedule_intake_once(&state);
        let filed = state.intake.filed_brief(&mission).unwrap().unwrap();
        assert_eq!(filed.state, crate::BriefState::Failed);
        assert_eq!(filed.outcome.unwrap().reason(), Some(reason.as_str()));
        assert!(
            state
                .intake
                .audit_records()
                .unwrap()
                .iter()
                .any(|record| record.action == "sleeper.superseded"
                    && record.target.starts_with(&mission)),
            "the supersede is audited"
        );
        assert_eq!(told(&state, "superseded").len(), 1);

        assert_eq!(fire_at(&state, FIRST + DAY + 80, &mut warned), 1);
        run_attempt(&state).await;
        let runs = runs(&state, &mission);
        assert_eq!(
            runs.iter().map(|run| run.number).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(
            crate::directorates::m::scorecard::judge(&runs[0]),
            crate::directorates::m::scorecard::Judgment::Withdrawn,
            "a stall already counted is not counted again as the Agent's failure"
        );
        stop(&state);
    }

    #[tokio::test]
    async fn an_operator_s_run_now_supersedes_a_run_that_is_not_stalled_and_fires_as_the_next_run()
    {
        let root = tempfile::tempdir().unwrap();
        let mut state = order_state(root.path(), "first-attempt-blocks the tree.", false);
        let mut warned = BTreeSet::new();
        at(&mut state, FIRST + 60);
        assert_eq!(fire_at(&state, FIRST + 60, &mut warned), 1);
        assert!(schedule_intake_once(&state));
        let mission = standing_mission(&state);
        schedule_queued_once(&state).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;

        // Asked for by hand, the run is not the Agent's to blame: nothing supersedes it unasked.
        supersede_stalled(&state).await;
        assert_eq!(
            super::super::tests::mission_state(&state, &mission).state,
            MissionState::Blocked
        );
        let sleeper = state.roster.operation("G").unwrap().sleepers["nightly"].clone();
        let label = crate::manual_label(FIRST + 120);
        let ran = crate::run_sleeper_now(
            state.intake.as_ref(),
            ("G", "nightly", &sleeper),
            ("ana", FIRST + 120, true),
            "universal-exports",
            true,
        )
        .unwrap();
        assert_eq!(ran, crate::RunNow::Requested(label.clone()));

        supersede_stalled(&state).await;
        let superseded = super::super::tests::mission_state(&state, &mission);
        assert_eq!(superseded.state, MissionState::Failed);
        let reason = superseded.failure.unwrap();
        assert!(
            reason.contains(&label) && reason.contains("ana"),
            "{reason}"
        );
        assert!(
            state
                .intake
                .audit_records()
                .unwrap()
                .iter()
                .any(|record| record.action == "sleeper.superseded"),
            "the supersede is audited"
        );
        schedule_intake_once(&state);
        assert_eq!(
            fire_at(&state, FIRST + 180, &mut warned),
            1,
            "the manual window fires"
        );
        let approval = state
            .intake
            .sleeper_authorization("G", "nightly")
            .unwrap()
            .unwrap();
        assert!(approval.fire_request.is_none(), "and its request is spent");
        run_attempt(&state).await;
        let runs = runs(&state, &mission);
        assert_eq!(
            runs.iter().map(|run| run.number).collect::<Vec<_>>(),
            [1, 2]
        );
        stop(&state);
    }

    /// The standing Mission after its first window, made with `brief:source` as its mint-time
    /// exposure although its brief no longer carries one, and a source a Run read itself.
    async fn minted_exposed(state: &DaemonState) -> crate::directorates::m::mission::Mission {
        let mut warned = BTreeSet::new();
        let id = run_window(state, FIRST, &mut warned).await;
        let mut missions = state.missions.lock().unwrap();
        let sources = ["brief:source".to_owned()];
        missions.expose(&id, &sources).unwrap();
        missions.mint_exposure(&id, &sources).unwrap();
        missions.expose(&id, &["tool:WebFetch".to_owned()]).unwrap();
        missions.get(&id).unwrap().clone()
    }

    #[tokio::test]
    async fn a_standing_mission_takes_a_changed_exposure_at_its_next_run() {
        let root = tempfile::tempdir().unwrap();
        let state = standing_state(root.path(), false);
        let mission = minted_exposed(&state).await;
        let gate = crate::station::server::medical::open_gate(&state, &mission);
        let sources: Vec<String> = gate.exposures().into_iter().map(|e| e.source).collect();
        assert!(
            !sources.iter().any(|source| source == "brief:source"),
            "the brief no longer exposes the Mission: {sources:?}"
        );
        assert!(
            gate.is_exposed(),
            "a source a Run read itself stays: {sources:?}"
        );
        stop(&state);
    }

    /// A window told of other people's comments starts exposed, so what an exposed Run may not hold
    /// is not issued to it.
    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_window_told_of_comments_is_exposed_before_its_credentials_are_issued() {
        let root = tempfile::tempdir().unwrap();
        let mut state = equipped_state(root.path(), "Tidy the tree.", false, "[\"007\"]");
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(
                crate::directorates::q::LoadoutCatalog::from_text(
                    crate::bootstrap::format::Format::Toml,
                    "[loadout.007]\nsecrets = [\"forge-token\"]\n",
                )
                .unwrap()
                .into_builder()
                .default_secret_provider("fake-secrets")
                .build(),
            )
            .build();
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;
        let comment = crate::directorates::registry::mission_issues::IssueReply {
            id: "c-1".to_owned(),
            mission_id: mission.clone(),
            tracker: "gh".to_owned(),
            item: "o/r#1".to_owned(),
            author_id: "1".to_owned(),
            author: "ann".to_owned(),
            body: "please also fix the docs".to_owned(),
            created: "2026-10-26T00:00:00Z".to_owned(),
            state: crate::directorates::registry::mission_issues::ReplyState::Ignored,
            operator: false,
            dropped: None,
        };
        assert!(state.intake.store_issue_reply(&comment).unwrap());
        run_window(&state, FIRST + DAY, &mut warned).await;

        let briefed: Vec<String> = testing::BRIEFS
            .lock()
            .unwrap()
            .iter()
            .filter(|(of, _)| *of == mission)
            .map(|(_, context)| context.join("\n"))
            .collect();
        let withheld = "withheld these secrets from its environment: forge-token";
        assert!(!briefed[0].contains(withheld), "{}", briefed[0]);
        assert!(briefed[1].contains("please also fix the docs"));
        assert!(briefed[1].contains(withheld), "{}", briefed[1]);
        let ran = runs(&state, &mission);
        let sources = |run: &RunRecord| -> Vec<String> {
            let exposures = run.exposure.iter();
            exposures.map(|each| each.source.clone()).collect()
        };
        assert_eq!(sources(&ran[0]), [""; 0]);
        assert_eq!(sources(&ran[1]), ["issue:gh"]);
        stop(&state);
    }

    #[tokio::test]
    async fn a_run_records_the_route_and_exposure_it_ran_on_and_a_changed_policy_reaches_the_timeline()
     {
        use crate::directorates::medical::exposure::Restriction;
        use crate::directorates::registry::timeline::TimelineDetailKey;

        let root = tempfile::tempdir().unwrap();
        let mut state = standing_state(root.path(), false);
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;
        let first = runs(&state, &mission);
        assert_eq!(
            first[0].restrictions.as_deref(),
            Some(&Restriction::ALL[..]),
            "the default policy restricts everything"
        );
        let ran_on = first[0].ran_on.as_ref().expect("the route is recorded");
        assert_eq!(ran_on.route.handler, "mock-standing");
        assert_eq!(ran_on.revision, None, "an unversioned roster");
        let events = |state: &DaemonState| {
            state
                .intake
                .timeline_events("G")
                .unwrap()
                .into_iter()
                .filter(|event| event.action == "exposure-changed")
                .collect::<Vec<_>>()
        };
        assert!(events(&state).is_empty(), "the first run changes nothing");

        // The Operation now only observes: the next Run starts under no restriction.
        let operations = root.path().join("operations.toml");
        let mut text = std::fs::read_to_string(&operations).unwrap();
        text.push_str(
            "
[operation.G.exposure]
preset = \"observe\"
",
        );
        std::fs::write(&operations, text).unwrap();
        state.roster = std::sync::Arc::new(
            crate::directorates::m::roster::Roster::read_dir(root.path()).unwrap(),
        );
        run_window(&state, FIRST + DAY, &mut warned).await;
        let both = runs(&state, &mission);
        assert_eq!(both[1].restrictions.as_deref(), Some(&[][..]));
        let changed = events(&state);
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert_eq!(changed[0].run.as_deref(), Some(both[1].id.as_str()));
        assert_eq!(
            changed[0]
                .detail
                .get(TimelineDetailKey::Removed)
                .map(String::as_str),
            Some("proposals, approvals, cables, secrets, issues")
        );
        assert!(changed[0].detail.get(TimelineDetailKey::Added).is_none());
        stop(&state);
    }

    #[tokio::test]
    async fn a_standing_mission_shows_the_exposure_its_next_run_will_use() {
        use crate::directorates::medical::exposure::Restriction;
        use crate::wire::NextExposure;

        let root = tempfile::tempdir().unwrap();
        let mut state = standing_state(root.path(), false);
        let mut warned = BTreeSet::new();
        let mission = run_window(&state, FIRST, &mut warned).await;
        let next = |state: &DaemonState| {
            NextExposure::of(&state.roster, "G", state.config.status().revision)
                .expect("the Operation is in the roster")
        };
        assert_eq!(
            next(&state).restrictions,
            Restriction::ALL,
            "the default policy restricts everything"
        );

        // The Operation now only observes: the shown exposure follows, and the Run that ended
        // keeps what it ran under.
        let operations = root.path().join("operations.toml");
        let mut text = std::fs::read_to_string(&operations).unwrap();
        text.push_str("\n[operation.G.exposure]\npreset = \"observe\"\n");
        std::fs::write(&operations, text).unwrap();
        state.roster = std::sync::Arc::new(
            crate::directorates::m::roster::Roster::read_dir(root.path()).unwrap(),
        );
        let shown = next(&state);
        assert_eq!(shown.restrictions, Vec::<Restriction>::new());
        assert_eq!(
            runs(&state, &mission)[0].restrictions.as_deref(),
            Some(&Restriction::ALL[..]),
            "a completed Run keeps what it ran under"
        );

        // The next Run is the re-mint: it starts under what was shown.
        run_window(&state, FIRST + DAY, &mut warned).await;
        let both = runs(&state, &mission);
        assert_eq!(
            both[1].restrictions.as_deref(),
            Some(&shown.restrictions[..])
        );
        stop(&state);
    }

    #[tokio::test]
    async fn a_launch_exposure_that_differs_from_mint_is_logged() {
        let root = tempfile::tempdir().unwrap();
        let state = standing_state(root.path(), false);
        let mission = minted_exposed(&state).await;
        let drift = crate::station::server::medical::exposure_drift(&mission, &[])
            .expect("an empty launch value differs from the minted one");
        assert!(drift.contains(mission.mission_id.as_str()), "{drift}");
        assert!(drift.contains("brief:source"), "{drift}");
        assert!(drift.contains("[]"), "{drift}");
        assert!(
            crate::station::server::medical::exposure_drift(&mission, &["brief:source".to_owned()])
                .is_none()
        );
        stop(&state);
    }

    /// A restart leaves the Mission blocked and waiting to re-attach. While a re-attach has not
    /// failed it may still come back; a harness that cannot be re-attached wedges the order until
    /// the next window.
    #[tokio::test]
    async fn a_window_supersedes_an_run_with_no_live_run_after_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let mut state = order_state(root.path(), "first-attempt-blocks the tree.", false);
        let mut warned = BTreeSet::new();
        at(&mut state, FIRST + 60);
        assert_eq!(fire_at(&state, FIRST + 60, &mut warned), 1);
        assert!(schedule_intake_once(&state));
        let mission = standing_mission(&state);
        schedule_queued_once(&state).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;

        // Blocked with its Run live is waiting, not stalled.
        at(&mut state, FIRST + DAY + 60);
        supersede_stalled(&state).await;
        assert_eq!(
            super::super::tests::mission_state(&state, &mission).state,
            MissionState::Blocked
        );

        // The restart: nothing live here and a re-attach pending, which has not failed yet.
        state.runs.lock().unwrap().remove(&mission);
        state
            .startup_recovery
            .lock()
            .unwrap()
            .insert(mission.clone());
        supersede_stalled(&state).await;
        assert_eq!(
            super::super::tests::mission_state(&state, &mission).state,
            MissionState::Blocked
        );

        state
            .retry_after
            .lock()
            .unwrap()
            .insert(mission.clone(), tokio::time::Instant::now());
        supersede_stalled(&state).await;
        let superseded = super::super::tests::mission_state(&state, &mission);
        assert_eq!(superseded.state, MissionState::Failed);
        assert!(
            superseded.failure.unwrap().contains("no live Run"),
            "the reason names what was found"
        );
        assert!(!state.startup_recovery.lock().unwrap().contains(&mission));
        schedule_intake_once(&state);
        assert_eq!(fire_at(&state, FIRST + DAY + 80, &mut warned), 1);
        stop(&state);
    }
}
