//! A start that cannot happen: its report, its backoff and the entries kept of it.

use sha2::{Digest, Sha256};

use super::*;
use crate::directorates::registry::mission_waits::{MissionWait, MissionWaitKind};

/// Says on `mission`, and once on its Operation's timeline, which step holds a claimed Mission
/// that has no Run yet, so a person is told and not left to read a Station that logged nothing.
pub(super) fn note_start_held(state: &DaemonState, mission: &Mission, step: &str, why: &str) {
    agents::note_waiting(state, mission, Some(format!("{step}: {why}")));
}

/// Start tries that failed in a row, by daemon (the address of its retry book) and Mission.
static START_FAILURES: Mutex<BTreeMap<(usize, String), u32>> = Mutex::new(BTreeMap::new());

/// What the last failed start of each Mission said, by daemon and Mission, until it starts or
/// leaves the queue; the check-in lists it as the entry's reason for waiting.
pub(super) static START_REASONS: Mutex<BTreeMap<(usize, String), String>> =
    Mutex::new(BTreeMap::new());

/// What a Mission's failed starts in a row said, by daemon and Mission, while the same reason
/// keeps coming: how often, and the Operation whose Report names it once one was filed.
pub(super) static START_SAME: Mutex<BTreeMap<(usize, String), SameStart>> =
    Mutex::new(BTreeMap::new());

/// The Missions whose start waits for a person, by daemon and Mission: none is tried by the clock.
static NEEDS_PERSON: Mutex<BTreeSet<(usize, String)>> = Mutex::new(BTreeSet::new());

pub(super) struct SameStart {
    reason: String,
    count: u32,
    reported: Option<String>,
}

/// The kind of Report that names a Mission whose start keeps failing for the same reason.
const START_BLOCKED: &str = "start_blocked";

/// The Report of a Mission that cannot start, as the Station files it.
fn start_blocked_filer() -> crate::directorates::registry::reports::ReportFiler {
    crate::directorates::registry::reports::ReportFiler::Watchdog
}

/// Why no wait starts `mission`: the harness of its Agent, of each route when it has several, is
/// nowhere this Station looks. `None` when one is found, and when the Station cannot tell.
pub(super) fn harness_gap(state: &DaemonState, mission: &Mission) -> Option<String> {
    let operation = mission.operation_id.as_deref();
    let agent = state
        .roster
        .agent(operation, mission.agent_id.as_deref()?)
        .ok()?;
    let mut environment =
        credentials::run_environment(state, &mission.loadouts, operation, &agent.env);
    credentials::with_own_path(&mut environment);
    let mut gap = None;
    for route in agent.route_list() {
        let handler = state
            .plugins
            .handler_from_settings(&route.handler, &route.handler_settings)
            .ok()?;
        let program = handler.program().ok().flatten()?;
        let mut environment = environment.clone();
        environment.extend(route.env.values().clone());
        let missing = crate::directorates::section_00::programs::missing_program(
            &agent.id,
            &program,
            &environment,
        )?;
        gap.get_or_insert(missing);
    }
    gap
}

/// Holds `mission`, whose start failed with `reason`, for a person: they are told at once, and it
/// is not tried by the clock. [`waits_for_a_person`] looks whether it can start.
pub(super) async fn hold_for_a_person(state: &DaemonState, mission: &Mission, reason: String) {
    let id = mission.mission_id.to_string();
    tracing::info!("Mission {id:?} did not start and waits for a person: {reason}");
    report_unstartable(state, mission, &reason, true);
    let key = (daemon_key(state), id.clone());
    START_FAILURES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key.clone())
        .or_insert(1);
    NEEDS_PERSON
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key);
    hold_start(state, &id, reason, None).await;
}

fn is_held_for_a_person(state: &DaemonState, mission_id: &str) -> bool {
    NEEDS_PERSON
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&(daemon_key(state), mission_id.to_owned()))
}

/// Whether `mission` is held for a person and what holds it is still so. When it is not, the
/// hold ends and the Mission is to be started now.
pub(super) fn waits_for_a_person(state: &DaemonState, mission: &Mission) -> bool {
    let id = mission.mission_id.as_str();
    if !is_held_for_a_person(state, id) {
        return false;
    }
    if harness_gap(state, mission).is_some() {
        return true;
    }
    NEEDS_PERSON
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&(daemon_key(state), id.to_owned()));
    if let Ok(mut retries) = state.retry_after.lock() {
        retries.remove(id);
    }
    false
}

/// Counts a failed start that said `reason`. After `[scheduler] start_report_after` of them in a
/// row that said the same, or the first when it is `lasting`, the Operation's charge and a person
/// are told in one Report that names the Mission, the reason and what to do. The Report closes when
/// the Mission starts or leaves the queue ([`forget_start_failures`]). A Mission that
/// [waits its turn](waits_its_turn) is not counted.
pub(super) fn report_unstartable(
    state: &DaemonState,
    mission: &Mission,
    reason: &str,
    lasting: bool,
) {
    let after = match state.station.limits().scheduler.start_report_after {
        0 => 0,
        _ if lasting => 1,
        after => after,
    };
    let Some(operation) = mission.operation_id.as_deref() else {
        return;
    };
    let key = (daemon_key(state), mission.mission_id.to_string());
    let about = mission.mission_id.to_string();
    if !lasting && waits_its_turn(state, mission) {
        if let Some(entry) = START_SAME
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&key)
        {
            entry.count = 0;
        }
        return;
    }
    // A Report the Station filed before it was started again is this Mission's still.
    let filed_before = !START_SAME
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains_key(&key)
        && observations::is_open(
            state,
            operation,
            &start_blocked_filer(),
            START_BLOCKED,
            &about,
        );
    let count = {
        let mut same = START_SAME.lock().unwrap_or_else(|e| e.into_inner());
        let entry = same.entry(key).or_insert_with(|| SameStart {
            reason: reason.to_owned(),
            count: 0,
            reported: filed_before.then(|| operation.to_owned()),
        });
        if entry.reason != reason {
            // Another reason is a new problem: counted again, and the Report says the new one.
            entry.reason = reason.to_owned();
            entry.count = 0;
        }
        entry.count = entry.count.saturating_add(1);
        if after != 0 && entry.count >= after {
            entry.reported = Some(operation.to_owned());
        }
        entry.count
    };
    if after == 0 || count < after {
        return;
    }
    let filer = start_blocked_filer();
    observations::reopen(state, operation, &filer, START_BLOCKED, &about);
    let who = mission
        .handle
        .clone()
        .unwrap_or_else(|| mission.mission_id.to_string());
    let agent = mission.agent_id.as_deref().unwrap_or("its Agent");
    let text = if lasting {
        format!(
            "Mission {who} of Operation {operation} needs a person: {reason}. Trying again changes \
             nothing, so the Station does not; it starts the Mission by itself once the harness is \
             found. Put that right, or cancel the Mission. This Report closes by itself when the \
             Mission starts."
        )
    } else {
        format!(
            "Mission {who} of Operation {operation} has failed to start {count} times in a row, \
             each for the same reason: {reason}. The Station goes on trying, with a longer wait \
             each time. Put right what the reason names \
             (the harness and the PATH of {agent}, the loadout, the Operation's workspace), or \
             cancel the Mission. This Report closes by itself when the Mission starts."
        )
    };
    observations::observe(
        state,
        observations::Observed {
            operation,
            filer,
            kind: START_BLOCKED,
            severity: crate::directorates::registry::logbook::Severity::Warning,
            about: &about,
            title: format!("Mission {who} cannot start: {reason}"),
            text,
            mission: Some(&about),
            links: Vec::new(),
        },
    );
}

/// `mission` started: what its failed starts left is forgotten and their Report closed, one this
/// Station filed before it was started again included.
pub(super) fn start_worked(state: &DaemonState, mission: &Mission) {
    let about = mission.mission_id.to_string();
    forget_start_failures(state, |id| id == about);
    if let Some(operation) = mission.operation_id.as_deref() {
        close_start_report(state, operation, &about);
    }
}

fn close_start_report(state: &DaemonState, operation: &str, mission: &str) {
    observations::close(
        state,
        operation,
        &start_blocked_filer(),
        START_BLOCKED,
        mission,
        "the Mission started, or left the queue",
    );
}

/// What names this daemon's entries in [`START_FAILURES`].
pub(super) fn daemon_key(state: &DaemonState) -> usize {
    Arc::as_ptr(&state.retry_after) as usize
}

/// How long to wait before the next try of `mission`, whose start failed once more with `error`:
/// `retry_backoff`, doubled for each failure in a row before it, up to `retry_backoff_max`, or as
/// long as the provider said when that is longer; and on top the Mission's own share of the spread.
pub(super) fn start_backoff(state: &DaemonState, mission: &Mission, error: &str) -> Duration {
    let id = mission.mission_id.as_str();
    let failures = {
        let mut tries = START_FAILURES.lock().unwrap_or_else(|e| e.into_inner());
        let count = tries.entry((daemon_key(state), id.to_owned())).or_insert(0);
        *count = count.saturating_add(1);
        *count
    };
    let limits = &state.station.limits().scheduler;
    let wait =
        Backoff::doubling(limits.retry_backoff.0, limits.retry_backoff_max.0).wait_after(failures);
    let spread = spread(wait, limits.retry_spread_permille, id, failures);
    wait.max(provider_wait(state, mission, error).unwrap_or_default()) + spread
}

/// What `mission_id` adds to its `wait` after `failures`: up to `permille` of it, the same each time
/// it is asked, and another part of it for each Mission and each failure.
fn spread(wait: Duration, permille: u16, mission_id: &str, failures: u32) -> Duration {
    let digest = Sha256::digest(format!("{mission_id}\n{failures}").as_bytes());
    let part = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    wait.mul_f64(f64::from(permille) / 1000.0 * (f64::from(part) / f64::from(u32::MAX)))
}

/// How long the provider's own words in `error` hold the next try back: until the reset they name
/// and `[accounts] reset_grace`, or for the wait they state, at most `[accounts] limit_horizon`.
/// `None` when they say neither, or when the Mission has another route or account to try.
fn provider_wait(state: &DaemonState, mission: &Mission, error: &str) -> Option<Duration> {
    let hit = crate::infer_limit(error, crate::DEFAULT_LIMIT_PHRASES)?;
    let now = state.clock.now();
    let stated = hit.retry_after.map(|wait| wait.as_secs());
    if stated.is_none() && hit.resets_at.is_none_or(|reset| reset <= now) {
        return None;
    }
    let agent = mission.agent_id.as_deref()?;
    if routes::has_another_way(state, mission.operation_id.as_deref(), agent) {
        return None;
    }
    let limits = &state.station.limits().accounts;
    let grace = limits.reset_grace.0.as_secs_f64().ceil() as i64;
    let until = parked_until(now, hit.resets_at, stated, 0, grace);
    let wait = Duration::from_secs(u64::try_from(until.saturating_sub(now)).unwrap_or(0));
    Some(wait.min(limits.limit_horizon.0))
}

/// The round of `mission_id` this Station holds: the `created` of the brief it claimed, empty for a
/// Mission that runs past its brief or came from none.
fn round_of(state: &DaemonState, mission_id: &str) -> io::Result<String> {
    let brief = state.intake.read_claimed(mission_id)?;
    Ok(brief.map(|brief| brief.created).unwrap_or_default())
}

/// Holds the next try of `mission_id`, whose start failed with `reason`, back for `wait`, or with
/// none until a person acts, and keeps that in the Registry, where this Station finds it when it
/// is started again.
pub(super) async fn hold_start(
    state: &DaemonState,
    mission_id: &str,
    reason: String,
    wait: Option<Duration>,
) {
    let key = (daemon_key(state), mission_id.to_owned());
    let failures = START_FAILURES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .copied()
        .unwrap_or(1);
    START_REASONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, reason.clone());
    if let Ok(mut retries) = state.retry_after.lock() {
        // A held Mission is still checked against the Registry now and then.
        let look = wait.unwrap_or(state.station.limits().scheduler.retry_backoff_max.0);
        retries.insert(mission_id.to_owned(), Instant::now() + look);
    }
    let until = wait.map(|wait| state.clock.now() as f64 + wait.as_secs_f64());
    let (worker, id) = (state.clone(), mission_id.to_owned());
    let kept = tokio::task::spawn_blocking(move || {
        let reason = credentials::mask(&worker, &id, &reason);
        let round = round_of(&worker, &id)?;
        let station = worker.station_id.as_str();
        let wait = MissionWait::new(id.as_str(), MissionWaitKind::Start, station, round, reason);
        worker
            .intake
            .keep_mission_wait(&wait.tried(failures, until))
    })
    .await;
    if let Ok(Err(error)) = kept {
        tracing::warn!(
            %error,
            "how long Mission {mission_id:?} waits is not kept: a restart would try it at once"
        );
    }
}

/// Takes up the waits of this Station's queued Missions as it left them, before its first round:
/// how often each start had failed, why, and when it is tried again. A wait of a Mission that is
/// queued no more, or of an earlier window of it, ends.
pub(super) fn restore_start_waits(state: &DaemonState) {
    let queued: BTreeSet<String> = state
        .missions
        .lock()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| mission.state == MissionState::Queued)
                .map(|mission| mission.mission_id.to_string())
                .collect()
        })
        .unwrap_or_default();
    if queued.is_empty() {
        return;
    }
    let station = state.station_id.as_str();
    let waits = match state
        .intake
        .station_mission_waits(station, MissionWaitKind::Start)
    {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!(%error, "the waits of failed starts could not be read");
            return;
        }
    };
    let now = state.clock.now() as f64;
    let longest = state.station.limits().accounts.limit_horizon.0;
    for wait in waits {
        let id = wait.mission_id.as_str();
        let current = match round_of(state, id) {
            Ok(round) => queued.contains(id) && round == wait.round,
            Err(error) => {
                tracing::warn!(%error, "the brief of Mission {id:?} could not be read");
                continue;
            }
        };
        if !current {
            end_start_wait(state, id);
            continue;
        }
        let key = (daemon_key(state), id.to_owned());
        START_FAILURES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone(), wait.failures);
        START_REASONS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, wait.reason.clone());
        let left = wait
            .until
            .and_then(|until| Duration::try_from_secs_f64(until - now).ok())
            .unwrap_or_default()
            .min(longest);
        if !left.is_zero()
            && let Ok(mut retries) = state.retry_after.lock()
        {
            retries.insert(id.to_owned(), Instant::now() + left);
        }
    }
}

fn end_start_wait(state: &DaemonState, mission_id: &str) {
    let ended =
        state
            .intake
            .end_mission_wait(mission_id, MissionWaitKind::Start, &state.station_id);
    if let Err(error) = ended {
        tracing::warn!(%error, "the wait of Mission {mission_id:?} could not be ended");
    }
}

/// The entries of this Station's own queue as its check-in lists them: Missions waiting to start
/// and those waiting to be resumed after a restart.
pub(super) fn queue_entries(state: &DaemonState) -> Vec<crate::wire::BoardQueueEntry> {
    let recovering = state
        .startup_recovery
        .lock()
        .map(|pending| pending.clone())
        .unwrap_or_default();
    let now = Instant::now();
    let Ok(missions) = state.missions.lock() else {
        return Vec::new();
    };
    let tries = START_FAILURES.lock().unwrap_or_else(|e| e.into_inner());
    let reasons = START_REASONS.lock().unwrap_or_else(|e| e.into_inner());
    missions
        .list()
        .into_iter()
        .filter_map(|mission| {
            let id = mission.mission_id.to_string();
            let recovering = recovering.contains(&id);
            if !(recovering || mission.state == MissionState::Queued && mission.agent_id.is_some())
            {
                return None;
            }
            let operation = mission.operation_id.clone()?;
            let needs_person = is_held_for_a_person(state, &id);
            let retry_in = state
                .retry_after
                .lock()
                .ok()
                .and_then(|retries| retries.get(&id).copied())
                .filter(|_| !needs_person)
                .map(|at| at.saturating_duration_since(now).as_secs_f64());
            Some(crate::wire::BoardQueueEntry {
                failures: tries
                    .get(&(daemon_key(state), id.clone()))
                    .copied()
                    .unwrap_or(0),
                waiting: mission
                    .waiting
                    .or_else(|| reasons.get(&(daemon_key(state), id.clone())).cloned()),
                mission_id: id,
                operation_id: operation,
                agent: mission.agent_id,
                state: if recovering { "recovering" } else { "queued" }.to_owned(),
                retry_in_secs: retry_in,
                needs_person,
            })
        })
        .collect()
}

/// The Missions of this Station's book that failed before any harness started, as its check-in
/// lists them, at most as many as `[registry.limits.briefs] records` allows: the Registry's
/// brief for each is filed failed and the app has no Run to show them by.
pub(super) fn failed_start_entries(state: &DaemonState) -> Vec<crate::wire::FailedStart> {
    let Ok(missions) = state.missions.lock() else {
        return Vec::new();
    };
    let room = state.intake.limits().briefs.records.or_max();
    missions
        .list()
        .into_iter()
        .rev()
        .filter(|mission| {
            mission.state == MissionState::Failed
                && mission.run_ids.is_empty()
                && mission.failure.is_some()
        })
        .filter_map(|mission| {
            Some(crate::wire::FailedStart {
                mission_id: mission.mission_id.to_string(),
                operation_id: mission.operation_id?,
                agent: mission.agent_id,
                reason: mission.failure,
            })
        })
        .take(room)
        .collect()
}

/// Forgets the failed start tries of every Mission of this Station that `gone` names.
pub(super) fn forget_start_failures(state: &DaemonState, gone: impl Fn(&str) -> bool) {
    let mut waited = Vec::new();
    if let Ok(mut tries) = START_FAILURES.lock() {
        tries.retain(|(daemon, mission), _| {
            let kept = *daemon != daemon_key(state) || !gone(mission);
            if !kept {
                waited.push(mission.clone());
            }
            kept
        });
    }
    for mission in waited {
        end_start_wait(state, &mission);
    }
    if let Ok(mut held) = NEEDS_PERSON.lock() {
        held.retain(|(daemon, mission)| *daemon != daemon_key(state) || !gone(mission));
    }
    if let Ok(mut reasons) = START_REASONS.lock() {
        reasons.retain(|(daemon, mission), _| *daemon != daemon_key(state) || !gone(mission));
    }
    // A Report that told a person the Mission cannot start ends with it.
    let ended: Vec<(String, String)> = {
        let mut same = START_SAME.lock().unwrap_or_else(|e| e.into_inner());
        let ended = same
            .iter()
            .filter(|((daemon, mission), _)| *daemon == daemon_key(state) && gone(mission))
            .filter_map(|((_, mission), entry)| Some((entry.reported.clone()?, mission.clone())))
            .collect();
        same.retain(|(daemon, mission), _| *daemon != daemon_key(state) || !gone(mission));
        ended
    };
    for (operation, mission) in ended {
        close_start_report(state, &operation, &mission);
    }
    state.failed_routes.retain(|mission| !gone(mission));
}

/// How many finished Missions of the book one check-in asks the Registry about, so a book of
/// thousands does not make the check-in's statements grow with it; each round takes the next
/// ones, and a round covers a book this size whole.
const PURGE_CHECKS: usize = 64;

/// Where the next round of [`drop_purged`] starts in the book.
static PURGE_CURSOR: AtomicUsize = AtomicUsize::new(0);

/// Drops the finished Missions of this Station's book that the Registry says were deleted,
/// as when a person deleted the Mission: nothing is left to settle or show, and the Mission
/// would otherwise stay on this Station's board and check-in until it restarted. A Registry
/// that cannot be read drops nothing; a Mission that came from no brief is never dropped.
pub(super) fn drop_purged(state: &DaemonState) {
    let finished: Vec<(String, Option<String>)> = state
        .missions
        .lock()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| {
                    is_terminal_state(mission.state) && mission.brief_digest.is_some()
                })
                .map(|mission| {
                    (
                        mission.mission_id.as_str().to_owned(),
                        mission.operation_id.clone(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if finished.is_empty() {
        return;
    }
    let start = PURGE_CURSOR.load(Ordering::Relaxed) % finished.len();
    let round = finished.len().min(PURGE_CHECKS);
    PURGE_CURSOR.store((start + round) % finished.len(), Ordering::Relaxed);
    for (id, operation) in finished.iter().cycle().skip(start).take(round) {
        // Only a definite answer drops a Mission: the Registry reads its records, has no brief
        // for this one and holds the tombstone a delete leaves. An error, a timeout, or a Registry
        // that is new or the wrong one (it answers empty for everything) drops nothing.
        if !matches!(state.intake.filed_brief(id), Ok(None))
            || !matches!(state.intake.mission_deleted(id), Ok(true))
        {
            continue;
        }
        let dropped = state
            .missions
            .lock()
            .is_ok_and(|mut missions| missions.forget_settled(id).unwrap_or(false));
        if !dropped {
            continue;
        }
        forget_start_failures(state, |gone| gone == id);
        tracing::info!("Mission {id:?} is dropped: its brief was deleted from the Registry");
        if let Some(operation) = operation {
            let event =
                TimelineEvent::new("mission", "dropped", operation, state.clock.now() as f64)
                    .station(state.station_id.clone())
                    .mission(id)
                    .detail(
                        TimelineDetailKey::Reason,
                        "its brief was deleted from the Registry",
                    );
            if let Err(error) = state.intake.record_event(&event) {
                tracing::warn!(%error, "timeline event of Mission {id:?} was not written");
            }
        }
    }
}

/// Why a queued Mission's brief no longer calls for it on this Station, from the Registry:
/// it is filed, back in the queue or held, claimed by another Station, or gone. `None` for a
/// Mission that came from no brief and for one the Registry cannot be asked about.
pub(super) fn superseded_by_registry(state: &DaemonState, mission: &Mission) -> Option<String> {
    if mission.brief_digest.is_none() || mission.runs_past_brief {
        return None;
    }
    let id = mission.mission_id.as_str();
    let Some(filed) = state.intake.filed_brief(id).ok()? else {
        return Some("its brief is gone from the Registry".to_owned());
    };
    match filed.state.as_str() {
        "done" | "failed" => Some(format!("its brief is filed {}", filed.state)),
        "claimed" => match state.intake.lease(id).ok()? {
            Some(lease) if lease.station() == state.station_id => None,
            Some(lease) => Some(format!(
                "its brief is claimed by Station {:?}",
                lease.station()
            )),
            None => Some("its brief is no longer claimed".to_owned()),
        },
        other => Some(format!(
            "its brief is {other} again, not claimed by this Station"
        )),
    }
}

/// `queued` without the Missions the Registry no longer wants started here (see
/// [`superseded_by_registry`]), as when a brief was withdrawn or a lease lapsed and the brief
/// went elsewhere: nothing would ever settle them, and they would be tried for good. Each is
/// dropped from the book, where it would come back after a restart, and logged once.
pub(super) async fn without_settled(state: &DaemonState, queued: Vec<Mission>) -> Vec<Mission> {
    if queued.is_empty() {
        return queued;
    }
    let reading = state.clone();
    let (queued, superseded) = tokio::task::spawn_blocking(move || {
        let superseded: BTreeMap<String, String> = queued
            .iter()
            .filter_map(|mission| {
                superseded_by_registry(&reading, mission)
                    .map(|why| (mission.mission_id.to_string(), why))
            })
            .collect();
        (queued, superseded)
    })
    .await
    .unwrap_or_default();
    if superseded.is_empty() {
        return queued;
    }
    let mut kept = Vec::with_capacity(queued.len());
    for mission in queued {
        let id = mission.mission_id.as_str();
        let Some(why) = superseded.get(id) else {
            kept.push(mission);
            continue;
        };
        let dropped = state
            .missions
            .lock()
            .is_ok_and(|mut missions| missions.forget_queued(id).unwrap_or(false));
        if !dropped {
            continue;
        }
        forget_start_failures(state, |gone| gone == id);
        tracing::info!("Mission {id:?} is dropped: {why}, nothing to start");
        if let Some(operation) = &mission.operation_id {
            let event =
                TimelineEvent::new("mission", "dropped", operation, state.clock.now() as f64)
                    .station(state.station_id.clone())
                    .mission(id)
                    .detail(TimelineDetailKey::Reason, why.clone());
            if let Err(error) = state.intake.record_event(&event) {
                tracing::warn!(%error, "timeline event of Mission {id:?} was not written");
            }
        }
    }
    kept
}

// Fails a queued Mission whose harness cannot be started, with the reason; its brief is filed
/// failed with it on the next intake pass.
pub(super) async fn fail_unstartable(state: &DaemonState, mission_id: &str, reason: &str) {
    let failed = state
        .missions
        .lock()
        .is_ok_and(|mut missions| missions.fail_for(mission_id, reason).is_ok());
    if !failed {
        return;
    }
    if let Ok(mut retries) = state.retry_after.lock() {
        retries.remove(mission_id);
    }
    sync_run_record(state, mission_id);
    publish_lifecycle(state, mission_id, MissionState::Failed);
    // The failed start already finished the safe house it made.
    let _ = finalize_mission_resources(state, mission_id, false, true).await;
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;

    use super::super::*;

    #[test]
    fn a_claims_backoff_grows_to_the_claim_backoff_max_and_no_further() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = control_only_state(dir.path(), "remote-harness");
        {
            let scheduler = &mut std::sync::Arc::make_mut(&mut state.station.limits).scheduler;
            scheduler.claim_backoff = crate::bounds::Seconds::new(5);
            scheduler.claim_backoff_max = crate::bounds::Seconds::new(20);
            // The start retries' own ceiling does not govern claims.
            scheduler.retry_backoff_max = crate::bounds::Seconds::new(600);
        }
        let error = std::io::Error::other("refused");
        for _ in 0..12 {
            health::claim_failed(&state, "capped", &error);
        }
        let wait = health::claim_retry_at(&state, "capped").unwrap() - unix_now();
        assert!(
            (15.0..=20.5).contains(&wait),
            "waits {wait} s, not more than 20"
        );
    }
}
