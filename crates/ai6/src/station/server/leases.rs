//! The Run lease and fence: holding, renewing and losing a Run to another Station.

use super::*;
use crate::directorates::m::mission::ParkedOn;
use crate::directorates::registry::store::recorded_window;

/// The Registry lease this Station holds on a Mission's Run, if any.
pub(super) fn run_hold(state: &DaemonState, mission_id: &str) -> Option<RunHold> {
    state
        .missions
        .lock()
        .ok()?
        .operation(mission_id)
        .and_then(|manifest| manifest.run)
}

/// Mirrors a Mission's state into its shared Run record, fenced by this Station's token,
/// and, while it holds the Run, counts a finished or stalled state on its Agent's record.
///
/// A refused token means another Station took the Run, so this Station stops acting on it and
/// `false` is answered; `true` otherwise.
pub(super) fn sync_run_record(state: &DaemonState, mission_id: &str) -> bool {
    let Some(hold) = run_hold(state, mission_id) else {
        return true;
    };
    let Some(mission) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned())
    else {
        return true;
    };
    let mut update = RunUpdate::default();
    if let Some(provider) = mission.run_ids.last() {
        update = update.provider_id(provider.as_str());
    }
    if let Some(account) = accounts::held(state, mission_id) {
        update = update.account(account);
    }
    let reason = if mission.state == MissionState::Parked {
        // Only a provider's limit parks a Mission; one on no pool account names none.
        Some(mission.parked_on.as_ref().map_or_else(
            || "a usage limit of its provider is reached".to_owned(),
            ParkedOn::reason,
        ))
    } else {
        mission.blocked_reason.clone()
    };
    update = update.result(
        RunResult::new(ai6_diptel::word_of(&mission.state))
            .reason(reason.map(|reason| credentials::mask(state, mission_id, &reason)))
            .denied_tools(mission.denials.len())
            .changes(mission.safe_house.as_ref().map(|house| house.changes.len())),
    );
    update = match mission.state {
        MissionState::Queued => return true,
        MissionState::Parked => update
            .status(RunStatus::Parked)
            .parked_until(mission.parked_until.unwrap_or_default() as f64),
        state if is_terminal_state(state) => update.status(RunStatus::Ended),
        _ => update.status(RunStatus::Active),
    };
    match state
        .intake
        .update_run(&hold.id, &state.station_id, hold.fence, update)
    {
        // Only the Station that holds the Run counts what its Agent did.
        Ok(_) | Err(RunError::Ended) => {
            agents::count_mission(state, mission_id, hold.number);
            if is_terminal_state(mission.state) {
                let over = RunResult::new(ai6_diptel::word_of(&mission.state));
                standing::settle_window(state, mission_id, Some(&hold.id), &over);
            }
            true
        }
        Err(error @ (RunError::Stale | RunError::HeldBy(_) | RunError::BriefMoved { .. })) => {
            fence_out(state, mission_id, &hold, "status update", &error);
            false
        }
        Err(error) => {
            tracing::warn!("Run record {:?} not updated: {error}", hold.id);
            true
        }
    }
}

/// The claim of its brief this Station holds for a Mission: the brief's key and the claim's
/// generation. `None` for a Mission no brief of this Station's claims (one made another way).
pub(super) fn brief_claim(state: &DaemonState, mission_id: &str) -> Option<BriefGeneration> {
    state
        .intake
        .leases()
        .ok()?
        .iter()
        .find(|lease| {
            lease.station() == state.station_id
                && (lease.key() == mission_id
                    || lease.meta().mission_id.as_deref() == Some(mission_id))
        })
        .map(BriefGeneration::of)
}

/// Whether this Station still holds the brief its Mission's Run was launched under, at that
/// claim's generation. A step that leaves the Station (a gate request, a tracker write) is
/// taken only while it does; the Run is quiesced at the next check-in.
///
/// # Errors
///
/// [`RunError::BriefMoved`] once the brief is claimed again, `Io` when the Registry is unreadable.
#[cfg(any(feature = "cables-mcp", test))]
pub(super) fn brief_held(state: &DaemonState, mission_id: &str) -> Result<(), RunError> {
    let Some(hold) = run_hold(state, mission_id) else {
        return Ok(());
    };
    let Some(record) = state.intake.run(&hold.id)? else {
        return Ok(());
    };
    let Some(brief) = &record.brief else {
        return Ok(());
    };
    let lease = state.intake.lease(&brief.key)?;
    crate::directorates::registry::runs::check_brief(Some(brief), lease.as_ref(), &state.station_id)
}

/// Takes (or renews) this Station's lease on the Run a Mission is about to resume.
///
/// Another Station's live lease refuses the resume. A Mission whose record predates shared
/// Run records, or whose record is gone, gets a new one.
pub(super) fn acquire_run_hold(
    state: &DaemonState,
    mission: &Mission,
    provider_id: &RunId,
) -> Result<RunHold, ApiErrorResponse> {
    let mission_id = mission.mission_id.as_str();
    let existing = run_hold(state, mission_id);
    let taken = match &existing {
        Some(hold) => state
            .intake
            .take_run(&hold.id, &state.station_id, state.mission_lease()),
        None => Err(RunError::NotFound),
    };
    let record = match taken {
        // A Run resumed under a new claim of its brief is bound to that claim; the Registry
        // refuses the bind unless this Station holds it.
        Ok(record) => match brief_claim(state, mission_id) {
            Some(brief) if record.brief.as_ref() != Some(&brief) => state
                .intake
                .update_run(
                    &record.id,
                    &state.station_id,
                    record.fence,
                    RunUpdate::default().brief(brief),
                )
                .map_err(run_error)?,
            _ => record,
        },
        Err(RunError::NotFound) => {
            let attempt = existing.as_ref().map_or(1, |hold| hold.number);
            let mut new_run = NewRun::builder(new_uid(), mission_id, state.station_id.as_str())
                .handle(current_handle(state, mission_id))
                .provider_id(provider_id.as_str())
                .number(attempt, None)
                .build();
            if let Some(brief) = brief_claim(state, mission_id) {
                // What a Run of a standing Mission came to is filed for the window it records.
                let filed = state.intake.filed_brief(&brief.key).ok().flatten();
                if let Some(window) = filed
                    .as_ref()
                    .and_then(|filed| recorded_window(&filed.brief))
                {
                    new_run = new_run.into_builder().window(window).build();
                }
                new_run = new_run.into_builder().brief(brief).build();
            }
            if let Some(operation) = &mission.operation_id {
                new_run = new_run.into_builder().operation(operation.as_str()).build();
            }
            if let Ok(theater) = run_theater(state, mission.operation_id.as_deref()) {
                new_run = new_run.into_builder().theater(theater).build();
            }
            open_run(state, new_run).map_err(run_error)?
        }
        Err(error) => return Err(run_error(error)),
    };
    let hold = RunHold {
        id: record.id,
        number: record.number,
        fence: record.fence,
    };
    if existing.as_ref() != Some(&hold) {
        state
            .missions
            .lock()
            .map_err(|_| internal_error())?
            .set_hold(mission_id, hold.clone())
            .map_err(mission_error)?;
    }
    Ok(hold)
}

/// Adds a resume to the start record of the Run this Station holds for a Mission. `false`
/// when the Registry refused it because the Run is another Station's now.
pub(super) fn record_resumed_start(
    state: &DaemonState,
    mission_id: &str,
    handler: &str,
    provider_id: &RunId,
    prompt: PromptRecord,
    loadouts: Vec<RanLoadout>,
) -> bool {
    let Some(hold) = run_hold(state, mission_id) else {
        return true;
    };
    let start = RunStart::new(
        state.clock.now() as f64,
        handler,
        state.station_id.as_str(),
        RunHistory::Resumed {
            provider_id: provider_id.as_str().to_owned(),
        },
        prompt,
    );
    let mut update = RunUpdate::default().started(start);
    if !loadouts.is_empty() {
        update = update.loadouts(loadouts);
    }
    if let Err(error) = state
        .intake
        .update_run(&hold.id, &state.station_id, hold.fence, update)
    {
        match error {
            // The Run went to another Station while its harness started: nothing here may go on.
            RunError::Stale | RunError::HeldBy(_) | RunError::BriefMoved { .. } => {
                fence_out(state, mission_id, &hold, "start record", &error);
                return false;
            }
            error => tracing::error!("Run record {:?} start not recorded: {error}", hold.id),
        }
    }
    true
}

/// What the Mission is called now: its handle in the Registry, else the one this Station
/// recorded, else its ID. A branch, a run's handle or a tracker comment takes it when written.
pub(super) fn current_handle(state: &DaemonState, mission_id: &str) -> String {
    if let Ok(Some(found)) = state.intake.resolve_mission(mission_id)
        && found.mission_id == mission_id
    {
        return found.handle;
    }
    state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).and_then(|m| m.handle.clone()))
        .unwrap_or_else(|| mission_id.to_owned())
}

/// Opens a run's Run record, as the next run when this one already has a record: one
/// another Station wrote, for a Mission this Station knows of no earlier run at.
pub(super) fn open_run(state: &DaemonState, mut run: NewRun) -> Result<RunRecord, RunError> {
    loop {
        match state.intake.open_run(run.clone(), state.mission_lease()) {
            Err(RunError::Exists) => {
                run = run.next_run().ok_or(RunError::Exists)?;
            }
            opened => return opened,
        }
    }
}

fn run_error(error: RunError) -> ApiErrorResponse {
    match error {
        RunError::HeldBy(station) => {
            conflict(&format!("Station {station:?} holds this Run's lease"))
        }
        RunError::Stale | RunError::Ended | RunError::Exists | RunError::NotFound => {
            conflict("the Run's Registry lease is no longer available to this Station")
        }
        error @ RunError::BriefMoved { .. } => conflict(&error.to_string()),
        error => runtime_error(error),
    }
}

/// Records why this Station's write to a Run record was refused: which operation, the fence
/// it held and who holds the Run now. It goes to the Operation's timeline and the log; the
/// Run record itself is the new holder's to write.
pub(super) fn note_fenced(
    state: &DaemonState,
    mission_id: &str,
    hold: &RunHold,
    operation: &str,
    error: &RunError,
) -> String {
    let now = match state.intake.run(&hold.id) {
        Ok(Some(record)) => format!(
            "Station {:?} at fence {}, status {:?}",
            record.station, record.fence, record.status
        ),
        _ => "not readable from the Registry".to_owned(),
    };
    let cause = if let RunError::BriefMoved { .. } = error {
        // The Run is still this Station's; the brief it works under is not. The harness is
        // detached and the Run kept as it is, for whoever holds the brief to resume.
        format!(
            "{operation} refused ({error}): the Run is detached, not cancelled, and kept \
             resumable; it is {now}; this Station held fence {}",
            hold.fence
        )
    } else {
        format!(
            "the Registry refused this Station's {operation} of its Run ({error}): it held \
             fence {}, and the Run is now held by {now}",
            hold.fence
        )
    };
    tracing::warn!("Mission {mission_id:?} fenced out: {cause}");
    // Each check-in meets the same refusal until the Mission is settled; the timeline hears of a
    // fence once.
    if let Ok(mut noted) = state.fenced_noted.lock() {
        if noted.len() >= 1024 {
            noted.clear();
        }
        if !noted.insert((hold.id.clone(), hold.fence)) {
            return cause;
        }
    }
    recovery::note_cause(
        state,
        mission_id,
        "fenced",
        Some(&hold.id),
        [
            (TimelineDetailKey::Reason, cause.clone()),
            (TimelineDetailKey::Control, operation.to_owned()),
        ],
    );
    cause
}

/// Stops acting on a Run whose lease another Station now holds.
///
/// The harness is closed but its safe house is left alone: the new holder resumes from it.
fn fence_out(
    state: &DaemonState,
    mission_id: &str,
    hold: &RunHold,
    operation: &str,
    error: &RunError,
) {
    note_fenced(state, mission_id, hold, operation, error);
    let operation = state
        .runs
        .lock()
        .ok()
        .and_then(|mut runs| runs.remove(mission_id))
        .inspect(|operation| operation.gate.close());
    credentials::release(state, mission_id);
    // The Station that took the lease re-attaches to a runner's harness, so it keeps running.
    if let Some(runner) = operation
        .as_ref()
        .and_then(|operation| operation.runner.as_ref())
    {
        runner.detached.store(true, Ordering::Release);
    }
    if let Some(operation) = operation
        && let Ok(run) = operation.run.lock()
    {
        let _ = run.interrupt();
        let _ = run.close();
    }
    if let Ok(mut missions) = state.missions.lock()
        && missions
            .get(mission_id)
            .is_some_and(|mission| !is_terminal_state(mission.state))
    {
        let _ = missions.transition(mission_id, MissionState::Abandoned);
    }
}

/// What a Station does with the Registry at each check-in. The lease renewals come first: the
/// rest of the round is slow on a distant Registry and must not make them late.
pub(super) fn check_in_round(state: &DaemonState) {
    renew_run_leases(state);
    health::surrender_stuck(state);
    drop_purged(state);
    // The Registry is asked who holds Headquarters only when a check is due, so a check-in's
    // statements do not grow with it.
    if health::canary_due(state, unix_now()) && holds_headquarters_now(state) {
        health::run_canaries(state, unix_now());
    }
    logins::renew_certificates(state);
    publish_station_check_in(state);
    accounts::tend(state);
    logins::serve_secret_requests(state);
    recovery::checkpoint_due(state);
    ephemeral::sweep(state);
    agents::enforce_clearances(state);
}

/// Whether this Station holds the Headquarters lease now.
fn holds_headquarters_now(state: &DaemonState) -> bool {
    let now = unix_now();
    state
        .intake
        .headquarters()
        .ok()
        .flatten()
        .is_some_and(|lease| lease.station() == state.station_id && lease.expires() > now)
}

/// Extends the lease on every Run this Station holds, fencing out any it has lost.
pub(super) fn renew_run_leases(state: &DaemonState) {
    let orphans = health::orphaned(state);
    let held = state
        .missions
        .lock()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| !is_terminal_state(mission.state))
                .filter_map(|mission| {
                    let hold = missions.operation(mission.mission_id.as_str())?.run?;
                    Some((mission.mission_id.to_string(), hold))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for (mission_id, hold) in held {
        if orphans.contains(&mission_id) {
            continue;
        }
        match state.intake.renew_run(
            &hold.id,
            &state.station_id,
            hold.fence,
            state.mission_lease(),
        ) {
            Ok(_) | Err(RunError::Ended) => {}
            Err(error @ (RunError::Stale | RunError::HeldBy(_) | RunError::BriefMoved { .. })) => {
                fence_out(state, &mission_id, &hold, "lease renewal", &error)
            }
            Err(error) => tracing::warn!("Run lease {:?} not renewed: {error}", hold.id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;

    use super::super::*;
    use super::ParkedOn;

    use crate::directorates::registry::store::FileRegistry;

    #[tokio::test]
    async fn a_station_that_lost_the_run_lease_is_fenced_out() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 2, 2);
        start_first_mission(&state).await;
        let hold = run_hold(&state, "mission-1").unwrap();

        // The lease lapsed while this Station was paused and another Station took it.
        let later = unix_now() + 3_600.0;
        let taken = FileRegistry::open(root.path().join("registry"))
            .take_run_at(&hold.id, "other-station", DEFAULT_LEASE, later)
            .unwrap();
        assert!(taken.fence > hold.fence);

        // Resuming is refused while the other Station's lease is live.
        let refused = resume_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(ResumeMission {
                message: None,
                environment: BTreeMap::new(),
            }),
        )
        .await;
        assert!(matches!(
            refused,
            Err(ApiErrorResponse(StatusCode::CONFLICT, _))
        ));

        // Its next write or renewal presents the old token and is refused; it stops acting.
        renew_run_leases(&state);
        assert!(state.runs.lock().unwrap().is_empty());
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .state,
            MissionState::Abandoned
        );
        let record = state.intake.run(&hold.id).unwrap().unwrap();
        assert_eq!(record.station, "other-station");
        assert_eq!(record.fence, taken.fence);
        let fenced = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .find(|event| event.kind == "run" && event.action == "fenced")
            .expect("the fence loss is on the Mission's timeline");
        assert_eq!(fenced.run.as_deref(), Some(hold.id.as_str()));
        let cause = &fenced.detail[TimelineDetailKey::Reason];
        assert!(cause.contains("other-station"), "{cause}");
        assert!(
            cause.contains(&format!("held fence {}", hold.fence)),
            "{cause}"
        );
        assert!(cause.contains(&format!("fence {}", taken.fence)), "{cause}");
        assert_eq!(
            fenced.detail[TimelineDetailKey::Control],
            "lease renewal",
            "the refused operation is named"
        );
    }

    #[tokio::test]
    async fn a_parked_run_keeps_why_it_is_parked_and_when_it_goes_on() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 2, 2);
        start_first_mission(&state).await;
        let until = unix_now() as i64 + 600;
        for (on, why) in [
            (None, "a usage limit of its provider is reached"),
            (
                Some(ParkedOn::new("pool/one", None)),
                "the usage limit of account pool/one is reached",
            ),
            (
                Some(ParkedOn::new("pool/one", None).sign_in(true)),
                "the account pool/one needs a sign-in",
            ),
        ] {
            state
                .missions
                .lock()
                .unwrap()
                .park_on("mission-1", until, on)
                .unwrap();
            assert!(sync_run_record(&state, "mission-1"));
            let run = state.intake.latest_run("mission-1").unwrap().unwrap();
            assert_eq!(run.status, RunStatus::Parked);
            assert_eq!(run.result.as_ref().unwrap().reason.as_deref(), Some(why));
            let wait = crate::RunWaits::new(state.intake.as_ref(), unix_now())
                .of(&[run])
                .unwrap();
            assert_eq!(wait.until, Some(until as f64));
            assert!(wait.words.contains(why), "{}", wait.words);
        }
    }

    #[tokio::test]
    async fn a_resumed_start_the_registry_refuses_fences_the_mission_out_with_its_cause() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 2, 2);
        start_first_mission(&state).await;
        let hold = run_hold(&state, "mission-1").unwrap();
        let later = unix_now() + 3_600.0;
        FileRegistry::open(root.path().join("registry"))
            .take_run_at(&hold.id, "other-station", DEFAULT_LEASE, later)
            .unwrap();

        let held = record_resumed_start(
            &state,
            "mission-1",
            "mock-agent",
            &RunId::try_new("provider-id-1").unwrap(),
            PromptRecord::new("go on", 100),
            Vec::new(),
        );

        // The resume is told it lost the Run, so it starts no pump; the status write says the
        // same, and a second refusal of the same fence is not written to the timeline again.
        assert!(
            !held,
            "a fenced-out start reports it no longer holds the Run"
        );
        assert!(!sync_run_record(&state, "mission-1"));
        assert!(state.runs.lock().unwrap().is_empty(), "nothing goes on");
        let fenced = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .find(|event| event.kind == "run" && event.action == "fenced")
            .expect("the refused start says why");
        assert_eq!(fenced.detail[TimelineDetailKey::Control], "start record");
        assert!(fenced.detail[TimelineDetailKey::Reason].contains("other-station"));
        let written = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "run" && event.action == "fenced")
            .count();
        assert_eq!(written, 1, "the same fence is on the timeline once");
    }

    #[tokio::test]
    async fn a_fence_is_noted_once_for_each_station_and_not_once_for_the_process() {
        let (first_root, second_root) =
            (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let stations = [
            capacity_test_state(first_root.path(), 2, 2),
            capacity_test_state(second_root.path(), 2, 2),
        ];
        let hold = RunHold {
            id: "run-noted-once".to_owned(),
            number: 1,
            fence: 7,
        };
        for state in &stations {
            for _ in 0..2 {
                note_fenced(state, "mission-1", &hold, "lease renewal", &RunError::Stale);
            }
        }
        for state in &stations {
            let written = state
                .intake
                .timeline_events("G")
                .unwrap()
                .into_iter()
                .filter(|event| event.kind == "run" && event.action == "fenced")
                .count();
            assert_eq!(
                written, 1,
                "each Station's timeline hears of the fence once"
            );
        }
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_gate_check_that_refuses_a_run_that_has_finished_leaves_its_mission_as_it_ended() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 2, 2);
        start_first_mission(&state).await;
        let run = state.runs.lock().unwrap()["mission-1"].run.clone();

        // The Run's last event was read while its gate was checked: its Mission is over and its
        // Run is out of the book when the refusal comes.
        state.runs.lock().unwrap().remove("mission-1");
        for next in [MissionState::Working, MissionState::Done] {
            state
                .missions
                .lock()
                .unwrap()
                .transition("mission-1", next)
                .unwrap();
        }
        let gave_up = recovery::give_up_after_gate_check(
            &state,
            "mission-1",
            &run,
            "the gate channel is unavailable after re-attach",
        );

        assert!(!gave_up);
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .state,
            MissionState::Done,
            "the finished Mission is not rewritten"
        );
        let on_timeline = |action: &str| {
            state
                .intake
                .timeline_events("G")
                .unwrap()
                .into_iter()
                .filter(|event| event.kind == "run" && event.action == action)
                .count()
        };
        assert_eq!((on_timeline("lost"), on_timeline("fenced")), (0, 0));
        let record = state
            .intake
            .run(&run_hold(&state, "mission-1").unwrap().id)
            .unwrap()
            .unwrap();
        assert_ne!(record.status, RunStatus::Lost);
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_gate_check_that_refuses_a_live_run_gives_it_up() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 2, 2);
        start_first_mission(&state).await;
        let run = state.runs.lock().unwrap()["mission-1"].run.clone();
        assert!(recovery::give_up_after_gate_check(
            &state,
            "mission-1",
            &run,
            "the gate channel is unavailable after re-attach",
        ));
        assert!(state.runs.lock().unwrap().is_empty());
        assert_ne!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .state,
            MissionState::Blocked,
            "the Mission is no longer waiting on a Run that is gone"
        );
    }

    #[tokio::test]
    async fn a_run_given_up_that_the_registry_no_longer_lets_this_station_lose_is_fenced_not_lost()
    {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 2, 2);
        start_first_mission(&state).await;
        let hold = run_hold(&state, "mission-1").unwrap();
        let later = unix_now() + 3_600.0;
        FileRegistry::open(root.path().join("registry"))
            .take_run_at(&hold.id, "other-station", DEFAULT_LEASE, later)
            .unwrap();

        recovery::give_up(&state, "mission-1", None, "its harness is gone");

        let on_timeline = |action: &str| {
            state
                .intake
                .timeline_events("G")
                .unwrap()
                .into_iter()
                .filter(|event| event.kind == "run" && event.action == action)
                .count()
        };
        assert_eq!(on_timeline("lost"), 0, "the Run is not lost on record");
        assert_eq!(on_timeline("fenced"), 1, "the timeline says why instead");
        assert_eq!(
            state.intake.run(&hold.id).unwrap().unwrap().station,
            "other-station"
        );
    }

    /// A Run whose handler declares compaction is compacted in its session and told to go on: no
    /// second Run starts.
    #[tokio::test]
    async fn a_run_that_fills_its_window_compacts_in_its_session_and_goes_on() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = limited_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-window-compact\"\n",
            1_000,
        );
        start_mission_one(&state).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let told = RECORDED_MESSAGES.lock().unwrap().iter().any(|(run, text)| {
                    run == "provider-id-window-compact" && text.contains("compacted to make room")
                });
                if told {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the Run is told to go on after its compaction");
        assert_eq!(
            run_hold(&state, "mission-1").unwrap().number,
            1,
            "the same Run, not a fresh one"
        );
        assert_ne!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .state,
            MissionState::Queued
        );
    }

    #[tokio::test]
    async fn a_run_whose_run_already_has_a_record_takes_the_next() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-spend\"\n");
        let brief: Brief = serde_json::from_value(serde_json::json!({
            "title": "Look", "id": "taken", "operation": "G", "agent": "007",
        }))
        .unwrap();
        create_intake_mission(
            &state,
            &brief,
            &MissionId::try_new("mission-t").unwrap(),
            ("G".to_owned(), "007".to_owned(), None),
        )
        .unwrap();
        // Another Station's first run: this one holds nothing and its record is closed to
        // nobody's knowledge here, so the start must not fail on the ID it would have used.
        let other = NewRun::builder("mission-t.1", "mission-t", "other")
            .number(1, None)
            .build();
        let open = state.intake.open_run(other, DEFAULT_LEASE).unwrap();
        state
            .intake
            .update_run(
                &open.id,
                "other",
                open.fence,
                RunUpdate::default().status(RunStatus::Ended),
            )
            .unwrap();
        start_mission_by_id(&state, "mission-t").await;
        let hold = run_hold(&state, "mission-t").unwrap();
        assert_eq!(hold.number, 2);
        assert!(crate::is_uid(&hold.id), "{}", hold.id);
        let record = state.intake.run(&hold.id).unwrap().unwrap();
        assert_eq!(record.predecessor.as_deref(), Some("mission-t.1"));
        assert_eq!(record.handle.as_deref(), Some("mission-t.2"));

        let opened = open_run(
            &state,
            NewRun::builder(crate::new_uid(), "mission-t", "here")
                .number(2, None)
                .build(),
        )
        .unwrap();
        assert_eq!(opened.number, 3, "a Mission has one record per attempt");
        assert_ne!(opened.id, hold.id);
        state.stopping.store(true, Ordering::Release);
    }

    #[test]
    fn an_operation_policy_says_the_model_each_agent_s_record_sets() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-agent\"\nmodel = \"opus\"\n\
             [agent.008]\nhandler = \"mock-agent\"\n",
        );
        let policy =
            serde_json::to_value(OperationPolicy::from_roster(&state.roster, "G").unwrap())
                .unwrap();
        let model = |id: &str| {
            policy["agents"]
                .as_array()
                .unwrap()
                .iter()
                .find(|agent| agent["id"] == id)
                .unwrap()["model"]
                .clone()
        };
        assert_eq!(model("007"), "opus");
        assert_eq!(model("008"), serde_json::Value::Null);
    }

    #[tokio::test]
    async fn cumulative_provider_usage_is_recorded_once_per_run_and_mission() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-spend\"\n[agent.007.env]\nMOCK_USAGE = \"100:10:5000,250:30:12000\"\n",
        );
        start_mission_one(&state).await;
        let usage = wait_for_usage(&state, "mission-1", |usage| usage.total.input == 250).await;

        assert_eq!(usage.total.output, 30);
        assert_eq!(usage.total.cost_micro_usd, 12_000);
        assert_eq!(usage.runs.len(), 1);
        let hold = run_hold(&state, "mission-1").unwrap();
        assert_eq!(usage.runs[&hold.id], usage.total);
        assert_eq!(
            usage.daily_cost_micro_usd.values().sum::<u64>(),
            12_000,
            "the cost counts toward one UTC day"
        );
        state.stopping.store(true, Ordering::Release);
    }
}
