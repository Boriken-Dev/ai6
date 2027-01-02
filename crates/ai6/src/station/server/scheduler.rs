//! Which Mission starts next: the reservation of a place, the scheduler loop and its once-a-pass steps.

use super::*;

pub(super) struct StartReservation {
    pub(super) starting: Arc<Mutex<BTreeSet<String>>>,
    pub(super) mission_id: String,
}

impl Drop for StartReservation {
    fn drop(&mut self) {
        if let Ok(mut starting) = self.starting.lock() {
            starting.remove(&self.mission_id);
        }
    }
}

pub(super) fn reserve_mission_start(
    state: &DaemonState,
    mission: &Mission,
    agent: &roster::Agent,
) -> Result<StartReservation, ApiErrorResponse> {
    let mission_id = mission.mission_id.to_string();
    let mut starting = state.starting.lock().map_err(|_| internal_error())?;
    if starting.contains(&mission_id) {
        return Err(conflict("Mission is already starting"));
    }

    let runs = state.runs.lock().map_err(|_| internal_error())?;
    let active_ids: BTreeSet<String> = starting
        .iter()
        .cloned()
        .chain(runs.keys().cloned())
        .collect();
    if active_ids.len() >= state.mission_capacity() {
        return Err(capacity_error("daemon Mission capacity is full"));
    }
    drop(runs);

    let active_missions = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .list()
        .into_iter()
        .filter(|active| active_ids.contains(active.mission_id.as_str()))
        .collect::<Vec<_>>();
    if let Some(full) = no_place_among(state, mission, agent, &active_missions)? {
        return Err(conflict(&full));
    }

    starting.insert(mission_id.clone());
    Ok(StartReservation {
        starting: state.starting.clone(),
        mission_id,
    })
}

/// Why the Missions running here, `active`, leave no place for `mission` in its Operation or with
/// its Agent.
fn no_place_among(
    state: &DaemonState,
    mission: &Mission,
    agent: &roster::Agent,
    active: &[Mission],
) -> Result<Option<String>, ApiErrorResponse> {
    if let Some(operation_id) = mission.operation_id.as_deref() {
        let operation = state
            .roster
            .operation(operation_id)
            .map_err(configuration_error)?;
        if operation.max_concurrent.is_some_and(|limit| {
            active
                .iter()
                .filter(|active| active.operation_id.as_deref() == Some(operation_id))
                .count()
                >= limit
        }) {
            return Ok(Some(format!(
                "Operation {operation_id:?} Mission capacity is full"
            )));
        }
    }
    Ok(agent
        .max_concurrent
        .is_some_and(|limit| {
            active
                .iter()
                .filter(|active| active.agent_id.as_deref() == Some(agent.id.as_str()))
                .count()
                >= limit
        })
        .then(|| format!("Agent {:?} Mission capacity is full", agent.id)))
}

/// Whether `mission` waits for something that comes by itself: a place in its Operation or with its
/// Agent, an account that is at its limit or in use, or the end of its Agent's quarantine.
pub(super) fn waits_its_turn(state: &DaemonState, mission: &Mission) -> bool {
    let operation = mission.operation_id.as_deref();
    let Some(agent) = mission
        .agent_id
        .as_deref()
        .and_then(|id| state.roster.agent(operation, id).ok())
    else {
        return false;
    };
    let running: BTreeSet<String> = state
        .runs
        .lock()
        .map(|runs| runs.keys().cloned().collect())
        .unwrap_or_default();
    let active: Vec<Mission> = state
        .missions
        .lock()
        .map(|missions| missions.list())
        .unwrap_or_default()
        .into_iter()
        .filter(|active| running.contains(active.mission_id.as_str()))
        .collect();
    matches!(no_place_among(state, mission, &agent, &active), Ok(Some(_)))
        || routes::waits_for_an_account(state, operation, &agent)
        || medical::is_quarantined(state, &agent.id, operation)
}

pub(super) fn reserve_existing_run_resume(
    state: &DaemonState,
    mission_id: &str,
) -> Result<StartReservation, ApiErrorResponse> {
    let mut starting = state.starting.lock().map_err(|_| internal_error())?;
    if !starting.insert(mission_id.to_owned()) {
        return Err(conflict("Mission is already resuming"));
    }
    Ok(StartReservation {
        starting: state.starting.clone(),
        mission_id: mission_id.to_owned(),
    })
}

pub(super) async fn scheduler_loop(base: DaemonState) {
    let desk = Arc::new(
        SourceDesk::new(
            base.station_id.clone(),
            base.station.limits().sources.clone(),
        )
        .cables(base.cables.clone())
        .board(base.charges.polls.clone()),
    );
    let mut next_station_check_in = Instant::now();
    let mut first = true;
    while !base.stopping.load(Ordering::Acquire) {
        let state = base.current();
        desk.set_limits(state.station.limits().sources.clone());
        desk.set_catalog(state.station.credentials.shared_catalog());
        // Registry calls block on files or a database: they run on the blocking pool, so a
        // slow Registry never stalls the async workers that serve Runs.
        let check_in = Instant::now() >= next_station_check_in;
        if check_in {
            next_station_check_in = Instant::now() + state.station.limits().scheduler.check_in.0;
        }
        let tick = state.clone();
        let starting = std::mem::take(&mut first);
        let _ = tokio::task::spawn_blocking(move || {
            if starting {
                stopped::take_up(&tick);
            }
            if check_in {
                check_in_round(&tick);
            }
            #[cfg(feature = "cables-mcp")]
            green_ink::ensure_shipped_classes(&tick);
            medical::lift_expired_quarantines(&tick);
            medical::enforce_quarantines(&tick);
            agents::repost_unqualified_all(&tick);
            verdicts::settle_held(&tick);
            verdicts::settle_ended_claims(&tick);
            assessing::settle(&tick);
            verification::answer_probe_requests(&tick);
            verification::retry_unknown_probes(&tick);
        })
        .await;
        // A renewal runs a harness's command: it never holds up the beat.
        if check_in && logins::begin_renewals(&state) {
            let renewing = state.clone();
            tokio::task::spawn_blocking(move || {
                logins::run_renewals(&renewing);
                logins::end_renewals(&renewing);
            });
        }
        // What a person asked of an account's usage is answered here, and a limit another Station
        // lifted resumes its Missions, and one account due on the timer is read. A reading asks a
        // harness, which may take a while: it never holds up the beat.
        if usage_reads::begin(&state) {
            let reading = state.clone();
            tokio::task::spawn_blocking(move || {
                usage_reads::tend(&reading);
                usage_reads::end(&reading);
            });
        }
        // A look asks harnesses, which may take minutes: it never holds up the beat.
        if check_in && models::begin(&state) {
            let looking = state.clone();
            tokio::task::spawn_blocking(move || {
                models::look(&looking);
                models::end(&looking);
            });
        }
        checkouts::tend(&state);
        super::sharing::keep(&state);
        #[cfg(feature = "cables-mcp")]
        {
            green_ink::deliver_decisions(&state).await;
            let sweeping = state.clone();
            let _ = tokio::task::spawn_blocking(move || green_ink::report_unspent(&sweeping)).await;
            cable_wakes::wake_idle(&state).await;
            issues::deliver_replies(&state).await;
            issues::deliver_proposal_outcomes(&state).await;
        }
        let lapsing = state.clone();
        let _ = tokio::task::spawn_blocking(move || credentials::revoke_lapsed(&lapsing)).await;
        review::advance(&state).await;
        preflight::advance(&state).await;
        schedule_recovered_once(&state).await;
        schedule_parked_once(&state).await;
        schedule_queued_once(&state).await;
        let intake = state.clone();
        let is_headquarters = tokio::task::spawn_blocking(move || {
            let is_headquarters = schedule_intake_once(&intake);
            #[cfg(feature = "cables-mcp")]
            if is_headquarters && SourceDesk::has_work(&intake.roster) {
                issues::review_publications(&intake);
            }
            is_headquarters
        })
        .await
        .unwrap_or_default();
        health::settle_source_boards(&state, is_headquarters);
        charges::tend(&state, is_headquarters, check_in).await;
        let telling = state.clone();
        let _ =
            tokio::task::spawn_blocking(move || assessing::retell(&telling, is_headquarters)).await;
        #[cfg(feature = "publisher")]
        if check_in {
            controls::stop_settled(&state).await;
        }
        if check_in {
            standing::supersede_stalled(&state).await;
        }
        if is_headquarters && check_in {
            let promoting = state.clone();
            let _ = tokio::task::spawn_blocking(move || promotion::round(&promoting)).await;
            let stewarding = state.clone();
            let _ = tokio::task::spawn_blocking(move || stewardship::round(&stewarding)).await;
            let purging = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                retention::tend(&purging, is_headquarters);
            })
            .await;
            let renewing = state.clone();
            let _ = tokio::task::spawn_blocking(move || logins::round(&renewing)).await;
        }
        if is_headquarters && SourceDesk::has_work(&state.roster) && desk.begin() {
            let (desk, plugins, roster, registry) = (
                desk.clone(),
                state.plugins.clone(),
                state.roster.clone(),
                state.intake.clone(),
            );
            // Provider calls block on the network, so they never run on an async worker.
            tokio::task::spawn_blocking(move || {
                desk.run(&plugins, &roster, registry.as_ref());
                desk.end();
            });
        }
        tokio::time::sleep(state.station.limits().scheduler.interval.0).await;
    }
}

/// Claims, recovers and places briefs; returns whether this Station holds the Headquarters lease.
pub(super) fn schedule_intake_once(state: &DaemonState) -> bool {
    let station = state.station_id.as_str();
    let is_headquarters = state.station.roles.contains(&StationRole::Control)
        && state
            .intake
            .elect(station, state.station.headquarters_lease)
            .unwrap_or_default();
    let orphans = health::orphaned(state);
    if is_headquarters && let Ok(expired) = state.intake.expired() {
        let stopped = stopped::Stopped::read(state);
        for lease in expired {
            // A Run the Registry already holds ended the Mission is filed as it ended, not run
            // again.
            if lease.station() != station && recovery::settle_ended_run(state, &lease).is_some() {
                continue;
            }
            // Not recovered or declared lost for the silence of a Station that is off: the lease stays
            // as it is, lapsed and that Station's.
            if stopped.keeps(state, &lease) {
                continue;
            }
            if lease.station() != station
                && let Some(max_runs) = recovery::extract(state, &lease)
                    .max_runs(state.station.limits().scheduler.intake_runs)
                && let Ok(Some(LeaseRecovery::Failed)) =
                    state.intake.recover(&lease, max_runs, station)
            {
                standing::recovered_failed(state, lease.key());
            }
        }
        recovery::report_gone_verifying(state);
        recovery::report_stuck_verifying(state);
    }

    let Ok(leases) = state.intake.leases() else {
        return is_headquarters;
    };
    let listed = std::time::Instant::now();
    for lease in leases.iter().filter(|lease| lease.station() == station) {
        if let recovery::Adoption::Pending = recovery::adopt(state, lease) {
            let _ = state
                .intake
                .renew(lease.key(), station, state.mission_lease());
            continue;
        }
        // A Run the Registry already holds ended the Mission is settled, not renewed again.
        if recovery::settle_ended_own_claim(state, lease) {
            continue;
        }
        match ensure_leased_mission(state, lease, listed) {
            Ok(()) => {}
            // The roster may be behind the Registry and cannot be read: the claim is kept, and the
            // Mission made when it can.
            Err(Undecided::Behind(why)) => {
                accounts::note_unplaced(
                    state,
                    (lease.key(), ""),
                    lease.meta().operation.as_deref().unwrap_or_default(),
                    &why,
                    &why,
                );
                let _ = state
                    .intake
                    .renew(lease.key(), station, state.mission_lease());
                continue;
            }
            Err(Undecided::Refused(error)) => {
                let _ = finish_intake_claim(state, lease, &MissionOutcome::failed(error), false);
                continue;
            }
        }
        let held = lease.meta().mission_id.as_deref().unwrap_or(lease.key());
        if orphans.contains(held) {
            // Nothing runs for this claim, so renewing it would keep the brief from being placed.
            if lease.expires() <= unix_now() {
                recovery::give_up(state, held, None, "its claim had no live Run behind it");
            }
            continue;
        }
        if lease.expires() <= unix_now() + state.mission_lease().as_secs_f64() / 2.0 {
            let _ = state
                .intake
                .renew(lease.key(), station, state.mission_lease());
        }
        if finish_terminal_intake_claim(state, lease).is_some() {
            continue;
        }
    }

    if !is_headquarters {
        return false;
    }
    // Cancels are asked for through Universal Exports, which a Station reaches by publishing.
    #[cfg(feature = "publisher")]
    controls::settle_unconfirmed_cancels(state);
    let Ok(briefs) = state.intake.list_new() else {
        return true;
    };
    let listed = std::time::Instant::now();
    let Ok(mut leases) = state.intake.leases() else {
        return true;
    };
    let mut vetting = vetting::Round::new(state, &briefs, &leases);
    for brief in briefs {
        let Ok(mission_id) = mission_id_for_brief(&brief) else {
            continue;
        };
        if health::claim_backed_off(state, &brief.key()) {
            continue;
        }
        if let Some(operation) = brief.operation.as_deref()
            && let Some(why) = decision_pause(state, Some(operation), mission_id.as_str())
        {
            unplaced::waits(state, &brief, operation, &why);
            continue;
        }
        if !matches!(
            vetting.admit(&brief, mission_id.as_str()),
            vetting::Admission::Place
        ) {
            continue;
        }
        // The Source's own question, before a place is taken: is the work already on its branch?
        if !matches!(
            preflight::admit(state, &brief, mission_id.as_str()),
            vetting::Admission::Place
        ) {
            continue;
        }
        // The roster may be a poll behind the Registry: a brief for an Operation set a second ago
        // is decided on what the source holds now, and waits, with the reason, when that cannot be
        // read.
        let (assigned, fresh) =
            decide_after_reading(state, listed, |on| resolve_brief_assignment(on, &brief));
        let state = fresh.as_ref().unwrap_or(state);
        let (operation_id, named_agent, role_id) = match assigned {
            Ok(assignment) => assignment,
            Err(Undecided::Behind(why)) => {
                unplaced::unplaced(
                    state,
                    &brief,
                    brief.operation.as_deref().unwrap_or_default(),
                    &why,
                    "the configuration cannot be read, so what its brief names is not known yet",
                );
                continue;
            }
            Err(Undecided::Refused(error)) => {
                let meta = LeaseMeta::mission(mission_id.as_str());
                let claimed = state.intake.claim_with_lease(
                    Some(&brief.key()),
                    station,
                    state.mission_lease(),
                    meta,
                );
                if let Err(error) = &claimed {
                    health::claim_failed(state, &brief.key(), error);
                }
                if let Ok(Some(lease)) = claimed {
                    let _ = finish_intake_claim(
                        state,
                        &lease,
                        &MissionOutcome::Failed(Ended {
                            reason: Some(error),
                            placement: Some(true),
                            ..Ended::default()
                        }),
                        false,
                    );
                }
                continue;
            }
        };
        let PlacementChoice {
            station: execution_station,
            agent: agent_id,
            ..
        } = match place_brief(
            state,
            &brief,
            &operation_id,
            (named_agent.as_deref(), role_id.as_deref()),
            &leases,
        ) {
            Ok(choice) => choice,
            Err(reason) => {
                unplaced::unplaced(state, &brief, &operation_id, &reason, &reason);
                continue;
            }
        };
        let waits = accounts::intake_hold(state, &operation_id, &agent_id).or_else(|| {
            credentials::intake_gap(
                state,
                &operation_id,
                &agent_id,
                brief.data.loadouts_for_mission(),
            )
        });
        if let Some(why) = waits {
            unplaced::waits(state, &brief, &operation_id, &why);
            continue;
        }
        let meta = LeaseMeta {
            adopt: None,
            agent: Some(agent_id.clone()),
            mission_id: Some(mission_id.as_str().to_owned()),
            operation: Some(operation_id.clone()),
            role: Some(role_id.clone()),
        };
        if let Some(stop) = subtree_caps::spend_stop(state, &operation_id) {
            unplaced::unplaced(state, &brief, &operation_id, &stop.why, &stop.shown);
            continue;
        }
        let lease = match state.intake.claim_with_lease_within(
            Some(&brief.key()),
            &execution_station,
            state.mission_lease(),
            meta,
            &subtree_caps::guard(state, &operation_id),
        ) {
            Ok(LeaseClaim::Leased(lease)) => {
                health::claim_succeeded(state, &brief.key());
                unplaced::placed(state, &brief);
                lease
            }
            Ok(LeaseClaim::Capped(refusal)) => {
                let stop = subtree_caps::CapStop::of_claim(&operation_id, &refusal);
                unplaced::unplaced(state, &brief, &operation_id, &stop.why, &stop.shown);
                continue;
            }
            Ok(_) => continue,
            Err(error) => {
                health::claim_failed(state, &brief.key(), &error);
                continue;
            }
        };
        if lease.station() == station
            && let Err(error) = create_intake_mission(
                state,
                &brief,
                &mission_id,
                (operation_id, agent_id, role_id),
            )
        {
            let _ = finish_intake_claim(state, &lease, &MissionOutcome::failed(error), false);
        }
        leases.push(lease);
    }
    vetting.proposals();
    vetting.requeue_expired();
    true
}

pub(super) async fn schedule_recovered_once(state: &DaemonState) {
    if !state.station.roles.contains(&StationRole::Execution) {
        return;
    }
    let pending = state
        .startup_recovery
        .lock()
        .map(|missions| missions.iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();

    for mission_id in pending {
        if state.stopping.load(Ordering::Acquire) {
            break;
        }
        // A control may have ended the Mission or dropped it from the queue since the round began.
        let wanted = state
            .startup_recovery
            .lock()
            .map_or(true, |pending| pending.contains(&mission_id))
            && state.missions.lock().map_or(true, |missions| {
                missions
                    .get(&mission_id)
                    .is_some_and(|mission| !is_terminal_state(mission.state))
            });
        if !wanted {
            if let Ok(mut pending) = state.startup_recovery.lock() {
                pending.remove(&mission_id);
            }
            if let Ok(mut retries) = state.retry_after.lock() {
                retries.remove(&mission_id);
            }
            recovery::reattached(state, &mission_id);
            continue;
        }
        let now = Instant::now();
        let should_wait = state
            .retry_after
            .lock()
            .ok()
            .and_then(|retries| retries.get(&mission_id).copied())
            .is_some_and(|retry_at| retry_at > now);
        if should_wait {
            continue;
        }
        if settle_at_restart(state, &mission_id).await {
            if let Ok(mut pending) = state.startup_recovery.lock() {
                pending.remove(&mission_id);
            }
            if let Ok(mut retries) = state.retry_after.lock() {
                retries.remove(&mission_id);
            }
            continue;
        }

        let result = resume_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.clone()),
            Json(ResumeMission {
                message: None,
                environment: BTreeMap::new(),
            }),
        )
        .await;
        let retry_at = match result {
            Ok(_) => {
                recovery::reattached(state, &mission_id);
                None
            }
            Err(ApiErrorResponse(StatusCode::TOO_MANY_REQUESTS, _)) => break,
            Err(ApiErrorResponse(StatusCode::LOCKED, _)) => continue,
            Err(ApiErrorResponse(_, Json(error))) => {
                tracing::info!(
                    "Mission {mission_id:?} not re-attached yet: {}",
                    error.error
                );
                let (worker, id) = (state.clone(), mission_id.clone());
                tokio::task::spawn_blocking(move || recovery::reattach_failed(&worker, &id))
                    .await
                    .unwrap_or_else(|_| {
                        Some(
                            std::time::Instant::now()
                                + state.station.limits().scheduler.retry_backoff.0,
                        )
                    })
                    .map(Instant::from_std)
            }
        };
        match retry_at {
            Some(retry_at) => {
                if let Ok(mut retries) = state.retry_after.lock() {
                    retries.insert(mission_id, retry_at);
                }
            }
            None => {
                if let Ok(mut pending) = state.startup_recovery.lock() {
                    pending.remove(&mission_id);
                }
                if let Ok(mut retries) = state.retry_after.lock() {
                    retries.remove(&mission_id);
                }
            }
        }
    }
}

/// Settles a Mission the restart found working when nothing is left to resume: its brief ended
/// or went to another Station, or its Run record is gone, ended, lost or another Station's.
/// The Mission ends here, a run lost at restart is handed back to the Registry under the
/// Operation's `on_lost`, and `true` is answered. `false` leaves the Mission to be resumed.
pub(super) async fn settle_at_restart(state: &DaemonState, mission_id: &str) -> bool {
    let is_trial = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| {
            missions
                .get(mission_id)
                .map(|mission| mission.trial.is_some())
        })
        .unwrap_or(false);
    if is_trial {
        let worker = state.clone();
        let id = mission_id.to_owned();
        let _ = tokio::task::spawn_blocking(move || recovery::give_up_trial(&worker, &id)).await;
        return true;
    }
    let worker = state.clone();
    let id = mission_id.to_owned();
    let verdict = tokio::task::spawn_blocking(move || {
        let mission = worker.missions.lock().ok()?.get(&id).cloned()?;
        if let Some(why) = superseded_by_registry(&worker, &mission) {
            return Some((why, false));
        }
        let gone = match run_hold(&worker, &id) {
            None => Some("no Run was recorded".to_owned()),
            Some(hold) => match worker.intake.run(&hold.id) {
                Ok(None) => Some("its Run record is gone".to_owned()),
                Ok(Some(record))
                    if record.station != worker.station_id
                        || matches!(record.status, RunStatus::Ended | RunStatus::Lost) =>
                {
                    Some("its Run record is no longer this Station's to run".to_owned())
                }
                _ => None,
            },
        };
        gone.map(|why| (why, true))
    })
    .await
    .ok()
    .flatten();
    let Some((why, lost)) = verdict else {
        return false;
    };
    let worker = state.clone();
    let id = mission_id.to_owned();
    if lost {
        tracing::info!(error = %why, "Mission {mission_id:?} lost its Run at restart");
        let _ = tokio::task::spawn_blocking(move || {
            recovery::give_up_with(
                &worker,
                &id,
                None,
                "Run lost at restart",
                RunEnd::new(RunEndKind::StationGone),
            )
        })
        .await;
        return true;
    }
    tracing::info!(error = %why, "Mission {mission_id:?} is not resumed");
    let ended = transition_mission(
        State(state.clone()),
        axum::extract::Path(mission_id.to_owned()),
        Json(TransitionMission {
            state: MissionState::Abandoned,
        }),
    )
    .await;
    if let Err(ApiErrorResponse(_, Json(error))) = &ended {
        tracing::error!("Mission {mission_id:?} could not be ended: {}", error.error);
    }
    if ended.is_ok()
        && let Some(operation) = state
            .missions
            .lock()
            .ok()
            .and_then(|missions| missions.get(mission_id)?.operation_id.clone())
    {
        let event = TimelineEvent::new("mission", "dropped", &operation, state.clock.now() as f64)
            .station(state.station_id.clone())
            .mission(mission_id)
            .detail(TimelineDetailKey::Reason, why);
        let _ = state.intake.record_event(&event);
    }
    true
}

pub(super) async fn schedule_queued_once(state: &DaemonState) {
    if !state.station.roles.contains(&StationRole::Execution) {
        return;
    }
    let recovery_ids = state
        .startup_recovery
        .lock()
        .map(|missions| missions.clone())
        .unwrap_or_default();
    let queued = state
        .missions
        .lock()
        .ok()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| {
                    mission.state == MissionState::Queued && mission.agent_id.is_some()
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let held: BTreeSet<String> = queued
        .iter()
        .filter(|mission| waits_for_a_person(state, mission))
        .map(|mission| mission.mission_id.to_string())
        .collect();
    // An entry waiting out a backoff is checked against the Registry when its wait ends, and one
    // held for a person as often as the longest backoff.
    let now = Instant::now();
    let (mut waiting, ready): (Vec<Mission>, Vec<Mission>) =
        queued.into_iter().partition(|mission| {
            state
                .retry_after
                .lock()
                .ok()
                .and_then(|retries| retries.get(mission.mission_id.as_str()).copied())
                .is_some_and(|retry_at| retry_at > now)
        });
    let (still_held, ready): (Vec<Mission>, Vec<Mission>) = without_settled(state, ready)
        .await
        .into_iter()
        .partition(|mission| held.contains(mission.mission_id.as_str()));
    if let Ok(mut retries) = state.retry_after.lock() {
        let next = now + state.station.limits().scheduler.retry_backoff_max.0;
        retries.extend(
            still_held
                .iter()
                .map(|mission| (mission.mission_id.to_string(), next)),
        );
    }
    waiting.extend(still_held);
    let queued_ids = ready
        .iter()
        .chain(&waiting)
        .map(|mission| mission.mission_id.to_string())
        .collect::<BTreeSet<_>>();
    let parked_ids = state
        .missions
        .lock()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| mission.state == MissionState::Parked)
                .map(|mission| mission.mission_id.to_string())
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    if let Ok(mut retries) = state.retry_after.lock() {
        retries.retain(|mission_id, _| {
            queued_ids.contains(mission_id)
                || recovery_ids.contains(mission_id)
                || parked_ids.contains(mission_id)
        });
    }
    forget_start_failures(state, |mission_id| {
        !queued_ids.contains(mission_id) && !recovery_ids.contains(mission_id)
    });

    // A Station with no Chief of Station that can run takes no new work; what is running goes on.
    if let Some(why) = state.charges.work_hold() {
        for held in &ready {
            note_start_held(state, held, "held before it starts", &why);
        }
        return;
    }

    let mut ready = ready.into_iter();
    while let Some(mission) = ready.next() {
        if state.stopping.load(Ordering::Acquire) {
            break;
        }
        let mission_id = mission.mission_id.to_string();
        if !agents::reassign_if_unavailable(state, &mission) {
            continue;
        }

        let result = start_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.clone()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await;
        match result {
            Ok(_) => {
                if let Ok(mut retries) = state.retry_after.lock() {
                    retries.remove(&mission_id);
                }
                start_worked(state, &mission);
                if mission.waiting.is_some() {
                    agents::note_waiting(state, &mission, None);
                }
            }
            // No place on this Station is free: this Mission and every one queued behind it wait
            // for one, and say so.
            Err(ApiErrorResponse(StatusCode::TOO_MANY_REQUESTS, Json(error))) => {
                for held in std::iter::once(mission).chain(ready.by_ref()) {
                    note_start_held(state, &held, "waiting for a place to start", &error.error);
                }
                break;
            }
            Err(ApiErrorResponse(StatusCode::LOCKED, Json(error))) => {
                note_start_held(state, &mission, "held before it starts", &error.error);
                continue;
            }
            // Trying again finds the same: the Mission fails, and its brief with it.
            Err(ApiErrorResponse(StatusCode::UNPROCESSABLE_ENTITY, Json(error))) => {
                tracing::warn!(
                    "Mission {mission_id:?} cannot start, and fails: {}",
                    error.error
                );
                fail_unstartable(state, &mission_id, &error.error).await;
            }
            Err(ApiErrorResponse(StatusCode::FAILED_DEPENDENCY, Json(error)))
                if harness_gap(state, &mission).is_some() =>
            {
                hold_for_a_person(state, &mission, error.error).await;
            }
            Err(ApiErrorResponse(_, Json(error))) => {
                let wait = start_backoff(state, &mission, &error.error);
                tracing::info!(
                    "Mission {mission_id:?} did not start and will be tried again in {} s: {}",
                    wait.as_secs(),
                    error.error
                );
                report_unstartable(state, &mission, &error.error, false);
                hold_start(state, &mission_id, error.error, Some(wait)).await;
            }
        }
    }
}

/// Makes due every Mission parked on an account that is still out while its pools have another
/// with room. That account coming back is for the reset, or a reading of it, to say.
fn wake_parked(state: &DaemonState) {
    let now = state.clock.now();
    let waiting: Vec<_> = state
        .missions
        .lock()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| {
                    mission.state == MissionState::Parked
                        && mission
                            .parked_on
                            .as_ref()
                            .is_some_and(|on| accounts::is_out(state, &on.account))
                        && mission.parked_until.is_some_and(|until| until > now)
                })
                .collect()
        })
        .unwrap_or_default();
    for mission in waiting {
        let mission_id = mission.mission_id.as_str();
        // One that just failed to resume waits out its backoff.
        let backing_off = state.retry_after.lock().is_ok_and(|retries| {
            retries
                .get(mission_id)
                .is_some_and(|at| *at > Instant::now())
        });
        let operation = mission.operation_id.as_deref();
        let Ok(agent) = state
            .roster
            .agent(operation, mission.agent_id.as_deref().unwrap_or_default())
        else {
            continue;
        };
        let room = !backing_off
            && if agent.is_routed() {
                routes::room_after_limit(state, operation, &agent, "").0
            } else {
                accounts::room_for(state, operation, &agent)
            };
        if room && park_mission(state, mission_id, now) {
            tracing::info!("an account has room; Mission {mission_id:?} resumes");
        }
    }
}

/// Resumes parked Missions whose quota reset time has passed or whose pools have room again, on
/// the same Run where its session can go on.
pub(super) async fn schedule_parked_once(state: &DaemonState) {
    if !state.station.roles.contains(&StationRole::Execution) {
        return;
    }
    wake_parked(state);
    let due = state
        .missions
        .lock()
        .map(|missions| missions.due_parked(state.clock.now()))
        .unwrap_or_default();
    for mission in due {
        if state.stopping.load(Ordering::Acquire) {
            break;
        }
        let mission_id = mission.mission_id.to_string();
        let should_wait = state
            .retry_after
            .lock()
            .ok()
            .and_then(|retries| retries.get(&mission_id).copied())
            .is_some_and(|retry_at| retry_at > Instant::now());
        if should_wait {
            continue;
        }
        let result = resume_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.clone()),
            Json(ResumeMission {
                message: Some(LIMIT_RESET_MESSAGE.to_owned()),
                environment: BTreeMap::new(),
            }),
        )
        .await;
        match result {
            Ok(_) => {
                if let Ok(mut retries) = state.retry_after.lock() {
                    retries.remove(&mission_id);
                }
            }
            Err(ApiErrorResponse(StatusCode::TOO_MANY_REQUESTS, _)) => break,
            Err(ApiErrorResponse(StatusCode::LOCKED, _)) => continue,
            Err(_) => {
                if let Ok(mut retries) = state.retry_after.lock() {
                    retries.insert(
                        mission_id,
                        Instant::now() + state.station.limits().scheduler.retry_backoff.0,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;

    use super::super::*;

    use crate::directorates::m::config::MemoryProvider;

    use crate::directorates::registry::store::FileRegistry;

    use std::collections::VecDeque;
    use std::fs;

    use std::sync::Mutex;

    #[test]
    fn start_reservations_enforce_station_and_agent_capacity() {
        for (name, station_limit, agent_limit) in [("operation", 1, 2), ("agent", 2, 1)] {
            let root = tempfile::tempdir().unwrap();
            let state = capacity_test_state(root.path(), station_limit, agent_limit);
            let first = state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .clone();
            let second = state
                .missions
                .lock()
                .unwrap()
                .get("mission-2")
                .unwrap()
                .clone();
            let agent = state.roster.agent(Some("G"), "007").unwrap();

            let Ok(reservation) = reserve_mission_start(&state, &first, &agent) else {
                panic!("first Mission should reserve available capacity");
            };
            let Err(error) = reserve_mission_start(&state, &second, &agent) else {
                panic!("the configured capacity should prevent a second Mission");
            };
            assert_eq!(error.0, StatusCode::CONFLICT, "{name} capacity");
            drop(reservation);
        }
    }

    #[test]
    fn station_registry_capacity_overrides_the_daemon_default_immediately() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 4, 4);
        let first = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();
        let second = state
            .missions
            .lock()
            .unwrap()
            .get("mission-2")
            .unwrap()
            .clone();
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        let settings =
            crate::directorates::registry::store::StationSettings::try_new("test", 1).unwrap();
        state
            .intake
            .set_station_settings("test", &settings)
            .unwrap();

        let reservation = reserve_mission_start(&state, &first, &agent).unwrap();
        let Err(error) = reserve_mission_start(&state, &second, &agent) else {
            panic!("the live Station limit should prevent a second Mission");
        };
        assert_eq!(error.0, StatusCode::TOO_MANY_REQUESTS);
        drop(reservation);

        let settings =
            crate::directorates::registry::store::StationSettings::try_new("test", 2).unwrap();
        state
            .intake
            .set_station_settings("test", &settings)
            .unwrap();
        let first_reservation = reserve_mission_start(&state, &first, &agent).unwrap();
        let second_reservation = reserve_mission_start(&state, &second, &agent).unwrap();
        drop((first_reservation, second_reservation));
    }

    #[test]
    fn a_settings_read_that_fails_keeps_the_last_capacity() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 4, 4);
        let settings =
            crate::directorates::registry::store::StationSettings::try_new("test", 2).unwrap();
        state
            .intake
            .set_station_settings("test", &settings)
            .unwrap();
        assert_eq!(state.mission_capacity(), 2);
        // The record becomes unreadable, as a lost connection leaves a database one.
        let record = fs::read_dir(root.path().join("registry").join("station-settings"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::write(record, "{").unwrap();
        assert!(state.intake.station_settings("test").is_err());
        assert_eq!(
            state.mission_capacity(),
            2,
            "one failed read does not refuse every Mission"
        );
    }

    #[tokio::test]
    async fn a_limit_parks_the_mission_and_a_fake_clock_resumes_the_same_provider_id() {
        let root = tempfile::tempdir().unwrap();
        let (state, now) = limited_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-limit\"\n",
            MOCK_RESET - 3_600,
        );
        start_mission_one(&state).await;
        wait_for_state(&state, "mission-1", MissionState::Parked).await;

        let resume_at = MOCK_RESET + 15;
        let parked = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();
        assert_eq!(parked.parked_until, Some(resume_at));
        assert!(
            state.runs.lock().unwrap().is_empty(),
            "the harness is closed"
        );
        let event = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if let Some(event) = pop_event(&state, "mission-1") {
                    return event;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the limit is reported");
        assert_eq!(event.kind, LIMIT_EVENT);
        assert_eq!(event.limit.unwrap().resets_at, Some(MOCK_RESET));
        let hold = run_hold(&state, "mission-1").unwrap();
        let record = state.intake.run(&hold.id).unwrap().unwrap();
        assert_eq!(record.status, RunStatus::Parked);
        assert_eq!(record.parked_until, Some(resume_at as f64));

        // Before the reset nothing resumes.
        schedule_parked_once(&state).await;
        now.store(resume_at - 1, Ordering::SeqCst);
        schedule_parked_once(&state).await;
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .state,
            MissionState::Parked
        );
        assert!(state.runs.lock().unwrap().is_empty());

        // Once the clock passes the reset the same Run resumes.
        now.store(resume_at, Ordering::SeqCst);
        schedule_parked_once(&state).await;
        wait_for_done(&state, "mission-1").await;
        let done = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();
        assert_eq!(done.parked_until, None);
        let provider_ids: Vec<_> = done.run_ids.iter().map(RunId::as_str).collect();
        assert_eq!(provider_ids, ["provider-id-limited"]);
        assert_eq!(run_hold(&state, "mission-1").unwrap().id, hold.id);
        // The record is closed just after the Mission book says Done.
        tokio::time::timeout(Duration::from_secs(60), async {
            while state.intake.run(&hold.id).unwrap().unwrap().status != RunStatus::Ended {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the Run record is closed");
    }

    #[tokio::test]
    async fn a_limit_without_a_reset_time_waits_the_operation_fallback() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = limited_state(
            root.path(),
            "limit_fallback_secs = 90\n",
            "[agent.007]\nhandler = \"mock-limit\"\n[agent.007.env]\nMOCK_LIMIT_RESET = \"none\"\n",
            1_000,
        );
        start_mission_one(&state).await;
        wait_for_state(&state, "mission-1", MissionState::Parked).await;
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .parked_until,
            Some(1_090)
        );
    }

    #[tokio::test]
    async fn a_limit_that_states_its_wait_parks_for_it_instead_of_the_fallback() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = limited_state(
            root.path(),
            "limit_fallback_secs = 900\n",
            "[agent.007]\nhandler = \"mock-limit\"\n[agent.007.env]\nMOCK_LIMIT_RESET = \"none\"\nMOCK_LIMIT_RETRY_AFTER = \"120\"\n",
            1_000,
        );
        start_mission_one(&state).await;
        wait_for_state(&state, "mission-1", MissionState::Parked).await;
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .parked_until,
            Some(1_120),
            "the stated wait, not the 900 s fallback"
        );
    }

    #[tokio::test]
    async fn a_fresh_run_that_fills_the_window_too_fails_the_turn_with_the_reason() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = limited_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-window\"\n[agent.007.env]\nMOCK_WINDOW = \"always\"\nMOCK_WINDOW_KEY = \"twice\"\n",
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
        .expect("the first full window queues a fresh Run");
        schedule_queued_once(&state).await;
        let event = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if let Some(event) = pop_event(&state, "mission-1")
                    && event.kind == "failed"
                {
                    return event;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the second full window ends the turn");
        assert!(
            event
                .text
                .as_deref()
                .unwrap()
                .contains("even carried into a fresh session"),
            "{event:?}"
        );
    }

    #[tokio::test]
    async fn a_backup_policy_with_no_other_agent_still_waits_for_the_reset() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = limited_state(
            root.path(),
            "on_limit = \"backup\"\n",
            "[agent.007]\nhandler = \"mock-limit\"\n",
            1_000,
        );
        start_mission_one(&state).await;
        wait_for_state(&state, "mission-1", MissionState::Parked).await;
        let parked = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();
        assert_eq!(parked.agent_id.as_deref(), Some("007"));
    }

    #[tokio::test]
    async fn a_roster_built_in_code_and_any_registry_backend_run_a_brief_to_its_outcome() {
        let dir = tempfile::tempdir().unwrap();
        let checkout = dir.path().join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        let mut operation = roster::Operation::new("G");
        operation.path = Some(checkout);
        operation.max_concurrent = Some(1);
        let mut agent = roster::Agent::new("007");
        agent.handler = Some("mock-agent".to_owned());
        let source = MemoryProvider::new(
            Roster::builder()
                .operation(operation)
                .agent(agent)
                .build()
                .unwrap(),
        );
        // No configuration file exists anywhere: the roster is the source's.
        assert!(!dir.path().join("operations.toml").exists());
        let registry: Arc<dyn RegistryBackend> =
            Arc::new(FileRegistry::open(dir.path().join("registry")));
        let brief: Brief = serde_json::from_value(serde_json::json!({
            "title": "Inspect the operation", "id": "brief-1", "source": "manual",
            "operation": "G", "agent": "007"
        }))
        .unwrap();
        registry.submit_brief(&brief).unwrap();
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(source.load("").unwrap().roster),
            intake: registry,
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

        publish_station_check_in(&state);
        assert_eq!(
            state.intake.stations(DEFAULT_LEASE).unwrap()[0]
                .check_in()
                .common
                .operations,
            ["G"]
        );
        schedule_intake_once(&state);
        let mission_id = brief.key();
        let lease = state.intake.lease(&mission_id).unwrap().unwrap();
        assert_eq!(lease.meta().agent.as_deref(), Some("007"));
        schedule_queued_once(&state).await;
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let run = state.intake.latest_run(&mission_id).unwrap().unwrap();
        assert_eq!(run.provider_id.as_deref(), Some("provider-id-007"));

        {
            let mut missions = state.missions.lock().unwrap();
            missions
                .transition(&mission_id, MissionState::Working)
                .unwrap();
            missions
                .transition(&mission_id, MissionState::Done)
                .unwrap();
        }
        schedule_intake_once(&state);
        assert!(state.intake.lease(&mission_id).unwrap().is_none());
        assert!(
            dir.path()
                .join("registry/done")
                .join(format!("{mission_id}.json"))
                .is_file()
        );

        state.stopping.store(true, Ordering::Release);
        let event_pumps = std::mem::take(&mut *state.event_pumps.lock().unwrap());
        for event_pump in event_pumps {
            let _ = event_pump.await;
        }
    }

    #[test]
    fn headquarters_places_a_brief_where_its_agents_handler_is_not_on_headquarters() {
        let dir = tempfile::tempdir().unwrap();
        let state = control_only_state(dir.path(), "remote-harness");
        publish_station_check_in(&state);
        worker_check_in(&state, "worker-b", (0, 2), &["remote-harness"]);
        let key = queue_brief(&state, "elsewhere", None);

        assert!(schedule_intake_once(&state));
        let lease = state
            .intake
            .lease(&key)
            .unwrap()
            .expect("the brief is placed rather than failed for want of a local handler");
        assert_eq!(lease.station(), "worker-b");
        assert_eq!(lease.meta().agent.as_deref(), Some("007"));
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn a_claim_the_registry_fails_is_journaled_and_backed_off_not_retried_every_round() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = control_only_state(dir.path(), "remote-harness");
        let database = dir.path().join("registry.db");
        state.intake =
            Arc::new(crate::SqlRegistry::open(&format!("sqlite:{}", database.display())).unwrap());
        publish_station_check_in(&state);
        worker_check_in(&state, "worker-b", (0, 2), &["remote-harness"]);
        let key = queue_brief(&state, "doomed", None);
        // A database whose briefs refuse every lease, as a leftover NOT NULL column makes them.
        let other = coqui_db::Database::builder(
            coqui_db::Location::parse(&format!("sqlite:{}", database.display())).unwrap(),
        )
        .open()
        .unwrap();
        other
            .write(|tx| {
                tx.batch(
                    "CREATE TRIGGER refuse_leases BEFORE UPDATE OF lease_station ON ai6_rec_briefs \
                     BEGIN SELECT RAISE(ABORT, 'NOT NULL constraint failed: ai6_rec_briefs.attempt'); END",
                )
            })
            .unwrap();
        let failures = |state: &DaemonState| {
            health::degradations(state)
                .into_iter()
                .find(|degradation| degradation.kind == "claim" && degradation.subject == key)
        };

        assert!(schedule_intake_once(&state));
        assert!(state.intake.lease(&key).unwrap().is_none());
        assert!(health::claim_backed_off(&state, &key));
        let first = failures(&state).expect("the failed claim is reported degraded");
        assert!(first.reason.contains("1 time(s)"), "{}", first.reason);
        assert!(first.reason.contains("NOT NULL"), "{}", first.reason);

        assert!(schedule_intake_once(&state));
        let waiting = failures(&state).unwrap();
        assert!(
            waiting.reason.contains("1 time(s)"),
            "the next round leaves it alone while it backs off: {}",
            waiting.reason
        );

        // With no wait the claim is tried on the next round, and each failure is still counted.
        health::claim_succeeded(&state, &key);
        std::sync::Arc::make_mut(&mut state.station.limits)
            .scheduler
            .claim_backoff = crate::bounds::Seconds::new(0);
        assert!(schedule_intake_once(&state));
        assert!(failures(&state).unwrap().reason.contains("1 time(s)"));
        assert!(schedule_intake_once(&state));
        assert!(failures(&state).unwrap().reason.contains("2 time(s)"));

        other
            .write(|tx| tx.batch("DROP TRIGGER refuse_leases"))
            .unwrap();
        assert!(schedule_intake_once(&state));
        assert!(
            state.intake.lease(&key).unwrap().is_some(),
            "claimed once it can be"
        );
        assert!(failures(&state).is_none());
    }

    #[test]
    fn headquarters_judges_the_target_stations_published_capacity_not_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = control_only_state(dir.path(), "mock-agent");
        // Headquarters itself is full; that says nothing about the Stations it places on.
        state.max_concurrent_missions = 1;
        state
            .starting
            .lock()
            .unwrap()
            .insert("starting-at-hq".to_owned());
        publish_station_check_in(&state);
        worker_check_in(&state, "worker-a", (1, 1), &["mock-agent"]);
        worker_check_in(&state, "worker-b", (0, 1), &["mock-agent"]);
        let first = queue_brief(&state, "first", Some("007"));

        assert!(schedule_intake_once(&state));
        assert_eq!(
            state.intake.lease(&first).unwrap().unwrap().station(),
            "worker-b",
            "worker-a published that it runs as many Runs as it may"
        );

        let second = queue_brief(&state, "second", Some("007"));
        assert!(schedule_intake_once(&state));
        assert!(
            state.intake.lease(&second).unwrap().is_none(),
            "every Station is at its published capacity"
        );
        assert_eq!(state.intake.list_new().unwrap().len(), 1);
    }

    #[test]
    fn a_mission_with_no_harness_running_does_not_take_the_stations_place() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = test_state(
            dir.path(),
            "",
            "[agent.007]
handler = \"mock-agent\"
",
        );
        state.max_concurrent_missions = 1;
        publish_station_check_in(&state);
        let first = queue_brief(&state, "first", Some("007"));
        assert!(schedule_intake_once(&state));
        assert_eq!(
            state.intake.lease(&first).unwrap().unwrap().station(),
            "test"
        );

        // Leased and queued: the place is taken.
        let second = queue_brief(&state, "second", Some("007"));
        assert!(schedule_intake_once(&state));
        assert!(state.intake.lease(&second).unwrap().is_none());

        // Its harness has ended and it waits for someone to decide it: the place is free.
        {
            let mut missions = state.missions.lock().unwrap();
            missions
                .transition("manual--first", MissionState::Working)
                .unwrap();
            missions
                .transition("manual--first", MissionState::Verifying)
                .unwrap();
        }
        assert!(schedule_intake_once(&state));
        assert_eq!(
            state.intake.lease(&second).unwrap().unwrap().station(),
            "test"
        );
    }

    #[tokio::test]
    async fn a_trial_in_flight_at_a_restart_is_failed_and_its_workspace_removed() {
        let mission = "trial-restart";
        let trial = crate::directorates::registry::trials::example_trial();
        let (state, _run) =
            mock_run_state(mission, RunGate::default(), Some(trial), VecDeque::new());
        let kept = tempfile::tempdir().unwrap();
        let workspace = kept.path().join("trials").join("one").join("work");
        std::fs::create_dir_all(&workspace).unwrap();
        assert!(settle_at_restart(&state, mission).await);
        trials::remove_orphans(kept.path());
        let ended = mission_state(&state, mission);
        assert_eq!(ended.state, MissionState::Failed);
        assert!(ended.trial.is_some() && ended.trial_passed.is_none());
        assert!(!workspace.exists());
        assert!(!state.runs.lock().unwrap().contains_key(mission));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_check_in_round_reads_the_clearance_of_what_runs() {
        use crate::directorates::registry::clearance::ClearanceGrant;

        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n",
        );
        let mut limits = crate::station::limits::StationLimits::default();
        limits.scheduler.check_in = crate::bounds::Seconds(Duration::from_millis(50));
        state.station = StationConfig::builder().limits(limits).build();
        let mission = format!("clearance-round-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission).unwrap(),
                Some("G".to_owned()),
                "work".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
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
        let scheduler = tokio::spawn(scheduler_loop(state.clone()));
        let now = state.clock.now() as f64;
        state
            .intake
            .put_clearance_grant(&ClearanceGrant::lower("007", "G", "desk", "ops", now))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(120), async {
            while state.runs.lock().unwrap().contains_key(&mission) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("a check-in round stops the harness");
        state.stopping.store(true, Ordering::Release);
        let _ = scheduler.await;
    }

    /// The harness on the runner holds what the first Station issued; the second one never did.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_restarted_station_masks_the_secrets_of_the_run_it_takes_up_again() {
        const SECRET: &str = "fake-forge-token-0451";
        for readable in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let runner_dir = root.path().join("runner");
            let _runner = start_test_runner(&runner_dir).await;
            let hold = root.path().to_string_lossy().into_owned();
            DRIP_HOLDS.lock().unwrap().insert(hold.clone(), 8);
            let agents = format!(
                "[agent.007]\nhandler = \"mock-drip\"\n[agent.007.env]\n\
                 AI6_DRIP_HOLD = {hold:?}\nAI6_DRIP_SAYS = \"FORGE_TOKEN\"\n"
            );
            let station = |provider: &str| {
                let mut state = runner_station_of(root.path(), &runner_dir, &agents);
                let loadouts = credential_loadouts_from(provider);
                state.station = state
                    .station
                    .clone()
                    .into_builder()
                    .loadouts(loadouts)
                    .build();
                state
            };
            let first = station("fake-secrets");
            first
                .missions
                .lock()
                .unwrap()
                .record_loadouts("mission-1", &["007".to_owned()])
                .unwrap();
            let _ = start_mission(
                State(first.clone()),
                axum::extract::Path("mission-1".to_owned()),
                Json(StartMission {
                    working_directory: None,
                    initial_context: Vec::new(),
                    environment: BTreeMap::new(),
                }),
            )
            .await
            .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
            let mut seen = Vec::new();
            while ticks(&seen).0.len() < 2 {
                seen.push(wait_for_event(&first, "mission-1").await);
            }
            let says = |event: &AgentEvent| {
                event
                    .text
                    .as_ref()
                    .is_some_and(|text| text.contains(SECRET))
            };
            assert!(seen.iter().any(says), "the harness was given it: {seen:?}");
            drop(first.runs.lock().unwrap().remove("mission-1"));
            let event_pumps = std::mem::take(&mut *first.event_pumps.lock().unwrap());
            for event_pump in event_pumps {
                event_pump.await.unwrap();
            }
            let ledger = |state: &DaemonState| {
                state
                    .intake
                    .run_ledger("mission-1")
                    .unwrap()
                    .map(|ledger| ledger.text())
                    .unwrap_or_default()
            };
            assert!(!ledger(&first).contains(SECRET), "{}", ledger(&first));

            // The one that comes back may no longer reach the secret.
            let second = station(if readable {
                "fake-secrets"
            } else {
                "no-such-vault"
            });
            schedule_recovered_once(&second).await;
            assert!(second.runs.lock().unwrap().contains_key("mission-1"));
            let quoted = format!("refused: {SECRET}");
            let masked = credentials::mask(&second, "mission-1", &quoted);
            DRIP_HOLDS.lock().unwrap().remove(&hold);
            wait_for_done(&second, "mission-1").await;
            let unmasked: Vec<_> = second
                .intake
                .timeline_events("G")
                .unwrap()
                .into_iter()
                .filter(|event| event.kind == "credential" && event.action == "unmasked")
                .collect();
            if readable {
                assert_eq!(masked, "refused: [redacted]", "a reason, and a Report");
                // The Station files the last of it after the Mission's end.
                let deadline = std::time::Instant::now() + Duration::from_secs(60);
                while !ledger(&second).contains("tick 60") {
                    assert!(std::time::Instant::now() < deadline, "{}", ledger(&second));
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let kept = ledger(&second);
                assert!(!kept.contains(SECRET), "{kept}");
                assert!(unmasked.is_empty(), "{unmasked:?}");
            } else {
                let [said] = unmasked.as_slice() else {
                    panic!("one event: {unmasked:?}");
                };
                assert_eq!(said.detail[TimelineDetailKey::Secrets], "forge-token");
                assert!(!format!("{said:?}").contains(SECRET), "{said:?}");
            }
            second.stopping.store(true, Ordering::Release);
            let event_pumps = std::mem::take(&mut *second.event_pumps.lock().unwrap());
            for event_pump in event_pumps {
                event_pump.await.unwrap();
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_on_a_runner_outlives_its_station_and_a_restarted_station_replays_what_it_missed()
    {
        let root = tempfile::tempdir().unwrap();
        let runner_dir = root.path().join("runner");
        let _runner = start_test_runner(&runner_dir).await;
        // The harness is held a few ticks past what A needs, then only as far as the test says,
        // so neither A nor the runner can finish the Run before the test is ready for it.
        let hold = root.path().to_string_lossy().into_owned();
        DRIP_HOLDS.lock().unwrap().insert(hold.clone(), 8);

        // Station A starts the Mission; the harness runs on the runner, not in A.
        let first = runner_station(root.path(), &runner_dir);
        let _ = start_mission(
            State(first.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::from([("AI6_DRIP_HOLD".to_owned(), hold.clone())]),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        let manifest = first
            .missions
            .lock()
            .unwrap()
            .operation("mission-1")
            .unwrap();
        let key = manifest.runner.clone().expect("the runner Run is recorded");
        assert_eq!(manifest.terminal_provider, "mock-terminal");
        let mut seen = Vec::new();
        while ticks(&seen).0.len() < 5 {
            seen.push(wait_for_event(&first, "mission-1").await);
        }

        // Station A dies: it lets go of nothing and tells the runner nothing.
        let removed = first.runs.lock().unwrap().remove("mission-1");
        let crashed = removed.unwrap_or_else(|| {
            panic!(
                "Station A dropped the Run before it crashed: Mission {:?}; events {:?}",
                first.missions.lock().unwrap().get("mission-1"),
                std::iter::from_fn(|| pop_event(&first, "mission-1")).collect::<Vec<_>>()
            )
        });
        drop(crashed);
        // A's pump may have taken a tick past the fifth before it stopped; A received that
        // one, so the replay starts after it.
        let event_pumps = std::mem::take(&mut *first.event_pumps.lock().unwrap());
        tokio::time::timeout(Duration::from_secs(10), async {
            for event_pump in event_pumps {
                event_pump.await.unwrap();
            }
        })
        .await
        .expect("Station A's event pump stops once its Run is gone");
        while let Some(event) = pop_event(&first, "mission-1") {
            seen.push(event);
        }
        let (before, _) = ticks(&seen);
        assert_eq!(
            first
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .unwrap()
                .state,
            MissionState::Working
        );
        let link = RunnerLink::local(runner_dir.clone(), PathBuf::from("unused"));
        let at_crash = link.status(&key).unwrap().unwrap().last;
        DRIP_HOLDS.lock().unwrap().insert(hold.clone(), 8 + 20);
        // Polled, not slept: a loaded runner drips far slower than DRIP_INTERVAL.
        let unattended = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let status = link.status(&key).unwrap().unwrap();
                if status.ended || status.last >= at_crash + 5 {
                    return status;
                }
                tokio::time::sleep(DRIP_INTERVAL).await;
            }
        })
        .await
        .expect("the runner spools on without a Station");
        assert!(
            !unattended.ended,
            "the harness keeps running without a Station"
        );
        assert!(
            unattended.last >= at_crash + 5,
            "the runner kept spooling events: {at_crash} then {}",
            unattended.last
        );

        // Station A comes back with the same Mission book and re-attaches.
        let second = runner_station(root.path(), &runner_dir);
        assert!(
            second
                .startup_recovery
                .lock()
                .unwrap()
                .contains("mission-1")
        );
        schedule_recovered_once(&second).await;
        assert!(
            second
                .runs
                .lock()
                .unwrap()
                .get("mission-1")
                .is_some_and(
                    |operation| operation.runner.as_ref().map(|r| r.key.as_str())
                        == Some(key.as_str())
                ),
            "the restarted Station re-attached to the same runner Run"
        );
        DRIP_HOLDS.lock().unwrap().remove(&hold);
        let mut replayed = Vec::new();
        tokio::time::timeout(Duration::from_secs(60), async {
            while !ticks(&replayed).1 {
                if let Some(event) = pop_event(&second, "mission-1") {
                    replayed.push(event);
                } else {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        })
        .await
        .expect("the restarted Station receives the rest of the Run");
        wait_for_done(&second, "mission-1").await;

        // Every tick arrives: what A did not take is replayed, at most the last one twice.
        let (after, completed) = ticks(&replayed);
        assert!(completed);
        let last_before = *before.last().unwrap();
        assert!(
            after[0] <= last_before + 1 && after[0] >= last_before,
            "replay starts after the last tick A took ({last_before}): {after:?}"
        );
        assert_eq!(
            after,
            (after[0]..=DRIP_TICKS).collect::<Vec<_>>(),
            "no tick is lost or reordered"
        );
        // The acknowledgement is a notification the runner takes after the Station has its
        // events, so it lands after the Mission is done: waited for, not assumed.
        let report = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let report = link.status(&key).unwrap().unwrap();
                if report.ended && report.cursor == report.last {
                    return report;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("everything was acknowledged");
        assert!(report.ended);
        // The Station's pumps stop before the directory under the runner goes.
        second.stopping.store(true, Ordering::Release);
        let event_pumps = std::mem::take(&mut *second.event_pumps.lock().unwrap());
        for event_pump in event_pumps {
            event_pump.await.unwrap();
        }
    }
}
