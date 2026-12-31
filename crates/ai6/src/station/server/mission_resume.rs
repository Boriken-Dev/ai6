//! Resuming a Mission's Run, and the refusals that follow.

use super::*;
use crate::directorates::q::harness_accounts;

/// The new name of the pool a launch names, once a rename has taken `launched` out of the configuration: the
/// Run's record was renamed with it.
fn renamed_pool(state: &DaemonState, mission_id: &str, launched: Option<&str>) -> Option<String> {
    let catalog = state.station.credentials.catalog()?;
    if catalog.pool(launched?).is_some() {
        return None;
    }
    let run = state.intake.latest_run(mission_id).ok().flatten()?;
    run.launch?.pool.filter(|pool| catalog.pool(pool).is_some())
}

/// The route `mission`'s resume runs on, for a routed `agent`: the one its Run ran on, while
/// its harness is still held here or by a runner; otherwise by the resume rule
/// ([`routes::for_resume`]), which may leave it on the route with room, move it, queue a new
/// run or leave it waiting. The last two refuse this resume with the reason.
fn resume_route(
    state: &DaemonState,
    mission: &Mission,
    agent: &roster::Agent,
) -> Result<Option<routes::OnRoute>, ApiErrorResponse> {
    if !agent.is_routed() {
        return Ok(None);
    }
    let mission_id = mission.mission_id.as_str();
    let operation = mission.operation_id.as_deref();
    let Some(mut manifest) = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .operation(mission_id)
    else {
        return Err(conflict(
            "No durable AgentHandler settings are available to resume",
        ));
    };
    if let Some(pool) = renamed_pool(state, mission_id, manifest.pool.as_deref()) {
        manifest.pool = Some(pool);
        state
            .missions
            .lock()
            .map_err(|_| internal_error())?
            .set_operation(mission_id, manifest.clone())
            .map_err(|_| internal_error())?;
    }
    let earlier = roster::RouteRef::new(
        manifest.handler_provider.clone(),
        manifest.model.clone(),
        manifest.pool.clone(),
    );
    let active = state
        .runs
        .lock()
        .map_err(|_| internal_error())?
        .contains_key(mission_id);
    let on_runner = manifest.runner.is_some();
    if active || (on_runner && mission.state != MissionState::Parked) {
        let Some(route) = agent.route_named(&earlier) else {
            return Err(conflict(&format!(
                "route {earlier} is no longer on Agent {:?}",
                agent.id
            )));
        };
        let implicit = matches!(
            accounts::source_of(state, operation, &agent.on_route(&route)),
            accounts::Source::Unpooled
        )
        .then(|| routes::implicit_pool(&agent.id, &route));
        return Ok(Some(routes::OnRoute { route, implicit }));
    }
    let available = available_handlers(state);
    let place = routes::Place {
        refuses: &|route| {
            (!on_runner && !available.contains(&route.handler)).then(|| {
                format!(
                    "handler {:?} is not available on this Station",
                    route.handler
                )
            })
        },
        clearance: (!on_runner).then_some(agent.clearance.as_str()),
        review: vetting::is_review_mission(mission),
        loadouts: &mission.loadouts,
        private: None,
    };
    let last_account = state
        .intake
        .latest_run(mission_id)
        .ok()
        .flatten()
        .and_then(|record| record.account);
    let carried = accounts::carries_run(state, last_account.as_ref());
    match routes::for_resume(state, operation, agent, &earlier, carried, &place) {
        routes::ResumeOn::Stay(on) => Ok(Some(on)),
        routes::ResumeOn::Move(on) => {
            routes::record_chosen(state, operation, mission_id, &agent.id, "moved", &on);
            Ok(Some(on))
        }
        routes::ResumeOn::NewRun(why) => {
            if hand_off(state, mission_id, agent.id.clone()) {
                tracing::info!(error = %why, "Mission {mission_id:?} starts a new run");
            }
            Err(conflict(&format!(
                "a new run was queued on another route: {why}"
            )))
        }
        routes::ResumeOn::Wait(why) => Err(conflict(&why)),
    }
}

/// Queues `mission` again as a new run for `agent`, since its session cannot go on under
/// another account, and says why on the timeline. The refusal of the resume.
fn new_run_instead(
    state: &DaemonState,
    mission: &Mission,
    agent: &str,
    why: &str,
) -> ApiErrorResponse {
    let mission_id = mission.mission_id.as_str();
    credentials::release(state, mission_id);
    if hand_off(state, mission_id, agent.to_owned()) {
        accounts::note_not_moved(state, mission.into(), why);
        tracing::info!(error = %why, "Mission {mission_id:?} starts a new run");
    }
    conflict(&format!("a new run was queued: {why}"))
}

pub(super) async fn resume_mission(
    State(mut state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
    Json(request): Json<ResumeMission>,
) -> Result<(StatusCode, Json<StartedMission>), ApiErrorResponse> {
    let mission = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .get(&mission_id)
        .cloned()
        .ok_or_else(|| mission_error(MissionError::NotFound))?;
    if mission.trial.is_some() {
        return Err(conflict(
            "a trial is run once; queue another trial to repeat it",
        ));
    }
    if !mission.state.takes_resume() {
        return Err(conflict(
            "Only a blocked, stalled or parked Mission can resume",
        ));
    }
    check_decision_pause(&state, &mission)?;
    let agent_id = mission
        .agent_id
        .as_deref()
        .ok_or_else(|| configuration_error("Mission has no assigned Agent"))?;
    let unrouted_agent =
        agent_after_reading(&mut state, &mission, agent_id, configuration_error).await?;
    let resume_on = resume_route(&state, &mission, &unrouted_agent)?;
    let resume_agent = match &resume_on {
        Some(on) => unrouted_agent.on_route(&on.route),
        None => unrouted_agent.clone(),
    };
    let resume_loadouts = mission.loadouts.clone();
    let _reservation = if state
        .runs
        .lock()
        .map_err(|_| internal_error())?
        .contains_key(&mission_id)
    {
        reserve_existing_run_resume(&state, &mission_id)?
    } else {
        reserve_mission_start(&state, &mission, &resume_agent)?
    };
    let (
        handler_provider,
        terminal_provider,
        working_directory,
        environment,
        model,
        effort,
        cover_audit,
        safe_house,
        old_run,
        stored_run_id,
    ) = {
        let active = {
            let runs = state.runs.lock().map_err(|_| internal_error())?;
            runs.get(&mission_id).map(|operation| {
                (
                    operation.handler_provider.clone(),
                    operation.terminal_provider.clone(),
                    operation.working_directory.clone(),
                    operation.environment.clone(),
                    operation.model.clone(),
                    operation.effort.clone(),
                    operation.cover.clone(),
                    operation.safe_house.clone(),
                    Some(operation.run.clone()),
                    operation.run_id.clone(),
                )
            })
        };
        if let Some(active) = active {
            active
        } else {
            let operation = state
                .missions
                .lock()
                .map_err(|_| internal_error())?
                .operation(&mission_id)
                .ok_or_else(|| {
                    conflict("No durable AgentHandler settings are available to resume")
                })?;
            let safe_house = reopen_left_safe_house(&state, &mission, Some(&operation)).await?;
            (
                operation.handler_provider.clone(),
                operation.terminal_provider.clone(),
                operation.working_directory.clone(),
                credentials::run_environment(
                    &state,
                    &resume_loadouts,
                    mission.operation_id.as_deref(),
                    &resume_agent.env,
                ),
                operation.model,
                operation.effort,
                operation.cover,
                safe_house,
                None,
                None,
            )
        }
    };
    // A route may have moved it to another name for its model; what a route leaves out is the
    // Agent's, so the record names what runs.
    let (model, effort) = match &resume_on {
        Some(on) => (on.route.model.clone(), on.route.effort.clone()),
        None => (model, effort),
    };
    // A review resumes as it started: answer-only, on this Station's own host, with nothing
    // beyond what its harness needs to authenticate.
    let review = vetting::is_review_mission(&mission);
    if review {
        vetting::check_reviewer(&state, &unrouted_agent).map_err(configuration_error)?;
    }
    let mut environment = if review {
        vetting::review_environment(&environment)
    } else {
        environment
    };
    if let Some(on) = &resume_on {
        environment.extend(on.route.env.values().clone());
    }
    if !review {
        environment.extend(requested_environment(request.environment.clone()));
        configure_station_cover(
            &state.roster,
            mission.operation_id.as_deref(),
            &resume_agent.id,
            model.as_deref().unwrap_or_default(),
            &mut environment,
        )
        .map_err(configuration_error)?;
    }
    credentials::withhold_tracker_environment(&state, &mut environment);
    session_variables::provide_session(
        &mut environment,
        &session_variables::Session {
            handler: &handler_provider,
            model: model.as_deref(),
            project_root: Some(&working_directory),
        },
    );
    let resume_manifest = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .operation(&mission_id);
    let resume_mode = resume_manifest
        .as_ref()
        .map_or_else(ExecutionMode::default, |manifest| manifest.mode);
    let resume_theater = resume_manifest
        .as_ref()
        .and_then(|manifest| manifest.theater_id.clone())
        .unwrap_or_else(|| LOCAL_THEATER.to_owned());
    let resume_own_host = state
        .transports
        .theater(&resume_theater)
        .is_none_or(|theater| theater.access == TheaterAccess::Local);
    if resume_mode != ExecutionMode::Field || resume_own_host {
        credentials::with_own_path(&mut environment);
    }
    if review && !(resume_mode == ExecutionMode::Field && resume_own_host) {
        return Err(configuration_error(
            "a review runs only on this Station's own host",
        ));
    }
    let plan_stage = !review && review::in_plan_stage(&state, &mission);
    if plan_stage {
        let asked = state
            .plugins
            .handler_from_settings(&handler_provider, &resume_agent.handler_settings)
            .map_err(provider_error)?;
        if let Some(reason) =
            review::plan_stage_refusal(asked.as_ref(), resume_mode == ExecutionMode::RemoteHands)
        {
            return Err(conflict(&reason));
        }
    }
    // A Mission still asking its deciding question goes on holding only what reads.
    let deciding_stage = !review
        && !plan_stage
        && mission.trial.is_none()
        && preflight::in_deciding_stage(&mission)
        && {
            let asked = state
                .plugins
                .handler_from_settings(&handler_provider, &resume_agent.handler_settings)
                .map_err(provider_error)?;
            match preflight::reading_refusal(
                asked.as_ref(),
                resume_mode == ExecutionMode::RemoteHands,
            ) {
                None => true,
                Some(why) => {
                    preflight::dropped(&state, &mission_id, &why);
                    false
                }
            }
        };
    let held_to_reading = plan_stage || deciding_stage;
    let runner = match resume_mode {
        ExecutionMode::Field => {
            runner_link(&state, &resume_theater).map_err(configuration_error)?
        }
        ExecutionMode::RemoteHands => None,
    };
    // A Run its runner still supervises, or still has unread events of, is re-attached
    // instead of started again. A parked Mission's Run ended at its limit, and one stopped for
    // its clearance must start again under the new one.
    let stopped_for_clearance = mission.blocked_reason.as_deref() == Some(CLEARANCE_REASON);
    let reattach = match (
        &runner,
        resume_manifest
            .as_ref()
            .and_then(|manifest| manifest.runner.clone()),
        &old_run,
    ) {
        (Some(link), Some(key), None)
            if mission.state != MissionState::Parked && !stopped_for_clearance =>
        {
            let link = link.clone();
            tokio::task::spawn_blocking(move || link.status(&key))
                .await
                .map_err(|error| runtime_error(format!("runner status worker failed: {error}")))?
                .map_err(|why| {
                    unavailable(&format!("the Theater's runner cannot be reached: {why}"))
                })?
                .filter(|report| !report.ended || report.last > report.cursor)
        }
        _ => None,
    };
    // A harness taken up as it runs holds what it was launched with; a record that does not say
    // counts as the most, so a lowered clearance still reaches it.
    let launched_clearance = if reattach.is_some() {
        resume_manifest
            .as_ref()
            .and_then(|manifest| manifest.clearance.clone())
            .unwrap_or_else(|| "00".to_owned())
    } else if review {
        "desk".to_owned()
    } else if held_to_reading {
        READ_CLEARANCE.to_owned()
    } else {
        resume_agent.clearance.clone()
    };
    // A harness started again is given its overlays again; one still running keeps what it has.
    let mut resumed_overlays = crate::directorates::section_00::agent::RunOverlays::default();
    let mut resumed_digests = None;
    let mut resumed_knowledge = crate::station::overlays::RunKnowledge::default();
    let mut resumed_context = None;
    let mut resumed_theater_environment = None;
    if !review && reattach.is_none() {
        credentials::loadout_ready(&state, &resume_loadouts).map_err(|reason| conflict(&reason))?;
        let (worker, worker_loadouts, worker_operation) = (
            state.clone(),
            resume_loadouts.clone(),
            mission.operation_id.clone(),
        );
        let commands = !held_to_reading
            && crate::directorates::section_00::agent::clearance_runs_commands(
                &resume_agent.clearance,
            );
        let (worker_environment, worker_handler, worker_directory, worker_mission) = (
            environment.clone(),
            handler_provider.clone(),
            working_directory.clone(),
            mission_id.clone(),
        );
        // Only a route that trains on what it is sent needs the check.
        let worker_route = resume_on
            .as_ref()
            .map(|on| on.route.clone())
            .filter(|route| route.trains_on_input);
        let (worker_theater, here, harness_here) = (
            resume_theater.clone(),
            resume_mode == ExecutionMode::Field && resume_own_host,
            resume_mode == ExecutionMode::Field,
        );
        let delivered = tokio::task::spawn_blocking(move || {
            let issued = overlay_desk::prepare_for(
                &worker,
                &worker_loadouts,
                worker_operation.as_deref(),
                &worker_environment,
                &overlay_desk::Target {
                    theater: &worker_theater,
                    here,
                    harness_here,
                    commands,
                },
            )?;
            if let Some(route) = &worker_route
                && let Some((prepared, _)) = &issued
                && let Some(overlay) = prepared.private_overlay()
            {
                return Err(routes::private_overlay_refusal(route, overlay));
            }
            issued
                .map(|(issued, fit)| {
                    issued.deliver(
                        &fit,
                        crate::station::overlays::RunFacts {
                            environment: worker_environment,
                            handler: &worker_handler,
                            working_directory: &worker_directory,
                            key: &worker_mission,
                        },
                        &worker.station.overlay_keeper,
                    )
                })
                .transpose()
        })
        .await
        .map_err(|error| runtime_error(format!("overlay worker failed: {error}")))?
        .map_err(|reason| conflict(&reason))?;
        let before = resume_manifest
            .as_ref()
            .map_or(&[][..], |manifest| manifest.overlays.as_slice());
        let digests = delivered
            .as_ref()
            .map_or_else(Vec::new, |d| d.digests.clone());
        overlay_desk::report_change(
            &state,
            mission_id.as_str(),
            mission.operation_id.as_deref(),
            before,
            &digests,
        );
        resumed_digests = Some(digests);
        if let Some(delivered) = delivered {
            overlay_desk::report(
                &state,
                mission_id.as_str(),
                mission.operation_id.as_deref(),
                &delivered,
            );
            environment = delivered.environment;
            resumed_theater_environment = delivered.theater_environment;
            resumed_context = delivered.context;
            resumed_overlays = delivered.overlays;
            resumed_knowledge = delivered.knowledge;
            // The overlays' environment does not override what is the Station's to set.
            configure_station_cover(
                &state.roster,
                mission.operation_id.as_deref(),
                &resume_agent.id,
                model.as_deref().unwrap_or_default(),
                &mut environment,
            )
            .map_err(configuration_error)?;
        }
    }
    credentials::withhold_tracker_environment(&state, &mut environment);
    let run_id = stored_run_id
        .or_else(|| mission.run_ids.last().cloned())
        .or_else(|| reattach.as_ref().and_then(|report| report.run_id.clone()))
        .ok_or_else(|| conflict("Provider has not issued a Run ID yet"))?;
    acquire_run_hold(&state, &mission, &run_id)?;
    let exposure = medical::open_gate(&state, &mission);
    #[cfg(feature = "publisher")]
    let telemetry = state.publisher.as_ref().and_then(|publisher| {
        mission.operation_id.as_ref().map(|operation_id| {
            let telemetry = publisher.run(operation_id.clone(), mission.mission_id.clone());
            telemetry.set_mission_publication(MissionPublication {
                name: mission.name.clone(),
                prompt: mission.prompt.clone(),
                agent_id: mission.agent_id.clone(),
                role_id: mission.role_id.clone(),
                handler_provider: handler_provider.clone(),
                terminal_provider: terminal_provider.clone(),
                working_directory: working_directory.clone(),
                model: model.clone(),
                effort: effort.clone(),
                environment_keys: environment.keys().cloned().collect(),
                station_id: state.station_id.clone(),
                theater_id: run_theater(&state, Some(operation_id)).ok(),
                mode: resume_mode,
                provenance: mission.provenance.clone(),
            });
            telemetry.bind(run_id.clone());
            telemetry
        })
    });
    #[cfg(feature = "publisher")]
    let mut refused = RefusedResume {
        state: state.clone(),
        mission_id: mission_id.clone(),
        telemetry: telemetry.clone(),
    };
    let watchdog = Watchdog::with_config(resume_agent.limits.apply_to(&state.watchdog));
    let resume_wrapped =
        resume_mode == ExecutionMode::Field && !resume_own_host && runner.is_none();
    let in_process = match &runner {
        Some(_) => None,
        None => Some((
            harness_terminal(&state, &resume_theater, resume_wrapped, &terminal_provider)?,
            state
                .plugins
                .handler_from_settings(&handler_provider, &resume_agent.handler_settings)
                .map_err(provider_error)?,
        )),
    };
    // A harness started again is handed its Mission's loadouts again; one still running keeps
    // what it has.
    let (resumed_loadout, resumed_ran, ask_servers) =
        if review || held_to_reading || reattach.is_some() {
            (
                crate::directorates::section_00::loadout::RunLoadout::default(),
                Vec::new(),
                false,
            )
        } else {
            let issued = loadout_run::issue(
                &state,
                &mission,
                &resume_agent,
                resume_mode == ExecutionMode::RemoteHands,
                !resume_wrapped,
                in_process.as_ref().map(|(_, handler)| handler.as_ref()),
            )
            .map_err(|reason| conflict(&reason))?;
            (issued.loadout, issued.ran, issued.ask_servers)
        };
    // Its web policy is read again: a change to the Operation or the brief applies at once.
    let resumed_web = if review || held_to_reading || mission.trial.is_some() {
        Default::default()
    } else {
        web_run::for_launch(&state, mission_id.as_str(), mission.operation_id.as_deref())
    };
    let resume_remote = resume_mode == ExecutionMode::Field && !resume_own_host;
    // Its web tools go through a proxy of its own when its harness is on this host.
    let web_proxy = web_run::start_proxy(
        &state,
        &handler_provider,
        !resume_remote && reattach.is_none(),
        &resumed_web,
        &mut environment,
        (mission_id.as_str(), mission.operation_id.as_deref()),
    )
    .await
    .map_err(configuration_error)?;
    #[cfg(feature = "cables-mcp")]
    let cables_reason = optional_cables_reason(&state, &resume_theater, resume_wrapped);
    #[cfg(feature = "cables-mcp")]
    let cables_mcp = if let Some(operation_id) = mission
        .operation_id
        .as_deref()
        .filter(|_| !review && cables_reason.is_none())
    {
        let theater = state
            .roster
            .operation(operation_id)
            .ok()
            .and_then(|operation| operation.theater.clone());
        let mut endpoint = cables_mcp::Endpoint::start_with_exposure(
            state.cables.clone(),
            CablePrincipal::try_new(
                mission
                    .agent_id
                    .clone()
                    .ok_or_else(|| configuration_error("Mission has no assigned Agent"))?,
                operation_id.to_owned(),
                theater,
                state.station_id.clone(),
                None,
                Some(mission.mission_id.to_string()),
            )
            .map_err(|_| runtime_error("Cable Mission identity is invalid"))?,
            state.intake.clone(),
            resume_agent.clearance == "00",
            exposure.clone(),
        )
        .await
        .map_err(|error| runtime_error(format!("Cable MCP listener failed: {error}")))?;
        endpoint.open_green_ink(green_ink::Desk::new(state.clone()));
        endpoint.open_issue_tools(issues::IssueDesk::new(state.clone()));
        if secret_prompts::gets_secret_tools(&resume_agent.clearance, held_to_reading)
            && let Some(agent_id) = mission.agent_id.clone()
            && let Some(desk) = secret_prompts::desk_for(
                &state,
                secret_prompts::RunFacts {
                    operation: operation_id.to_owned(),
                    mission: mission.mission_id.to_string(),
                    agent: agent_id,
                    directory: std::path::PathBuf::from(&working_directory),
                },
            )
        {
            endpoint.open_secret_tools(desk);
        }
        if plan_stage {
            endpoint.open_plan_tools(review::PlanDesk::new(state.clone(), mission_id.clone()));
        }
        if deciding_stage {
            endpoint.open_verdict_tools(preflight::Desk::new(state.clone(), mission_id.clone()));
        }
        endpoint.open_compartment_tools(compartments::CompartmentDesk::new(state.clone()));
        endpoint.open_quota_tools(cables_mcp::QuotaDesk::new(state.clone()));
        endpoint.open_report_tools(
            reports::ReportDesk::new(state.clone()).with_knowledge(resumed_knowledge),
        );
        if let Some(role) = mission.role_id.as_deref() {
            endpoint.set_mission_role(role);
        }
        endpoint.add_environment(&mut environment);
        gate_environment(&state, &mut environment);
        endpoint
            .bind_run(Some(&run_id))
            .map_err(|_| runtime_error("Cable Run binding failed"))?;
        Some(endpoint)
    } else {
        None
    };
    #[cfg(feature = "cables-mcp")]
    let theater_mcp = if resume_mode == ExecutionMode::RemoteHands {
        if let Some(environment) = resumed_theater_environment.as_mut() {
            credentials::withhold_tracker_environment(&state, environment);
        }
        let theater_id = resume_manifest
            .as_ref()
            .and_then(|manifest| manifest.theater_id.clone())
            .unwrap_or_else(|| LOCAL_THEATER.to_owned());
        let operation = mission
            .operation_id
            .as_deref()
            .and_then(|id| state.roster.operation(id).ok());
        let root = remote_root(&state, operation, &theater_id);
        let (endpoint, _) = start_theater_tools(
            &state,
            &theater_id,
            root.as_deref(),
            &mut environment,
            (&mission, &resume_agent.id),
            resumed_theater_environment.take(),
            {
                let desk = review
                    || held_to_reading
                    || matches!(resume_agent.clearance.as_str(), "desk" | "read");
                (theater_mcp::OwnWay::of(&handler_provider, desk), desk)
            },
        )
        .await
        .map_err(configuration_error)?;
        Some(endpoint)
    } else {
        None
    };
    #[cfg(not(feature = "cables-mcp"))]
    if resume_mode == ExecutionMode::RemoteHands {
        return Err(configuration_error(
            "this build has no Theater tools, which remote-hands mode needs",
        ));
    }
    #[cfg(not(feature = "cables-mcp"))]
    drop(resumed_theater_environment);
    // Only the Cable tools serve what the overlays hold as knowledge.
    #[cfg(not(feature = "cables-mcp"))]
    drop(resumed_knowledge);
    let forward = Arc::new(Mutex::new(None));
    #[cfg(feature = "cables-mcp")]
    let cable = if resume_wrapped {
        route_cables(
            &state,
            &resume_theater,
            cables_mcp.as_ref(),
            &forward,
            &mut environment,
        )
        .await?
    } else {
        None
    };
    #[cfg(feature = "cables-mcp")]
    let relayed = runner
        .as_ref()
        .and_then(|_| runner_cables(&state, cables_mcp.as_ref(), &mut environment));
    let mut withheld_notice = None;
    // A harness a runner still supervises keeps the environment it started with, and the
    // account its Run record names: what it holds of secrets is read again for the masks alone.
    if reattach.is_some() {
        REATTACHED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((daemon_key(&state), mission_id.clone()));
        let record = run_hold(&state, &mission_id)
            .and_then(|hold| state.intake.run(&hold.id).ok().flatten());
        credentials::remember_run_environment(&state, &mission_id, &environment);
        if let Some(record) = record {
            accounts::reattach(&state, &mission, &record);
            let on = resume_on.as_ref();
            credentials::remember_reattached(&state, &mission, &resume_agent, on, &record);
        }
    } else if review {
        moved_requests::check_review(&state, &resume_agent, &mission.loadouts, &environment)
            .map_err(configuration_error)?;
    } else {
        let site = accounts::Site {
            resuming: true,
            on_station: resume_mode == ExecutionMode::RemoteHands || resume_own_host,
        };
        let left = state
            .intake
            .latest_run(&mission_id)
            .ok()
            .flatten()
            .and_then(|run| run.account);
        withheld_notice = match credentials::issue(
            &state,
            &mission,
            &resume_agent,
            resume_on.as_ref(),
            &exposure,
            site,
            &mut environment,
        ) {
            Ok(withheld) => credentials::withheld_notice(&withheld),
            // Another account has room, but this harness keeps no record to take there.
            Err(why)
                if harness_accounts::Harness::named(&handler_provider).is_none()
                    && left
                        .as_ref()
                        .is_some_and(|left| accounts::is_out(&state, &left.to_string()))
                    && accounts::room_for(
                        &state,
                        mission.operation_id.as_deref(),
                        &resume_agent,
                    ) =>
            {
                return Err(new_run_instead(&state, &mission, &resume_agent.id, &why));
            }
            Err(why) => return Err(configuration_error(why)),
        };
        // A Run on another account takes its session with it.
        if let Some(to) = accounts::held(&state, &mission_id).filter(|to| left.as_ref() != Some(to))
        {
            let restricted = matches!(launched_clearance.as_str(), "desk" | "read");
            let theater = (resume_mode == ExecutionMode::Field && !resume_own_host)
                .then(|| resume_theater.clone());
            let (worker, worker_mission) = (state.clone(), mission.clone());
            let (handler, directory, id) = (
                handler_provider.clone(),
                working_directory.clone(),
                run_id.clone(),
            );
            let history = resume_manifest
                .as_ref()
                .and_then(|manifest| manifest.history.clone());
            let worker_environment = environment.clone();
            let followed = tokio::task::spawn_blocking(move || {
                // Codex resumes no thread whose commands run in a Theater.
                if resume_mode == ExecutionMode::RemoteHands
                    && !restricted
                    && harness_accounts::Harness::named(&handler)
                        == Some(harness_accounts::Harness::Codex)
                {
                    return Err(format!(
                        "Codex does not resume a thread whose commands run in a Theater, so it \
                         cannot go on on account {to}"
                    ));
                }
                let client = theater
                    .map(|theater| worker.transports.client(&theater))
                    .transpose()?;
                accounts::follow(
                    &worker,
                    (&worker_mission).into(),
                    &handler,
                    &accounts::Left {
                        account: left.as_ref(),
                        history: history.as_deref(),
                        working_directory: &directory,
                        id: id.as_str(),
                    },
                    &worker_environment,
                    client.as_deref().map_or(
                        accounts::history::Host::Station,
                        accounts::history::Host::Theater,
                    ),
                )
            })
            .await
            .map_err(|error| runtime_error(format!("account move worker failed: {error}")))?;
            if let Err(why) = followed {
                return Err(new_run_instead(&state, &mission, &resume_agent.id, &why));
            }
        }
    }
    let history_after = accounts::history_directory(
        &state,
        &handler_provider,
        &environment,
        resume_mode == ExecutionMode::RemoteHands || resume_own_host,
    );
    // A harness started again that lacks a server ends the Mission, as its own report would.
    if ask_servers
        && let Err(reason) = mcp_server::check_run(
            &state,
            &mission_id,
            &resumed_loadout,
            &environment,
            &working_directory,
        )
        .await
    {
        let failed = state
            .missions
            .lock()
            .is_ok_and(|mut missions| missions.fail_for(&mission_id, &reason).is_ok());
        if failed {
            sync_run_record(&state, &mission_id);
            publish_lifecycle(&state, &mission_id, MissionState::Failed);
            #[cfg(feature = "publisher")]
            {
                refused.telemetry = None;
            }
        }
        let _ = finalize_mission_resources(&state, &mission_id, false, false).await;
        return Err(unstartable(reason));
    }
    // A harness that is started again does nothing until it reads a message; one still running
    // on its runner is in its turn.
    let tracker_secrets = credentials::tracker_secrets(&state, |name| std::env::var(name).ok());
    let message = request
        .message
        .or_else(|| reattach.is_none().then(|| RESUMED_MESSAGE.to_owned()))
        .map(|text| tracker_secrets.redact(&text));
    let ledger_message = message.clone();
    let resume_prompt = PromptRecord::new(
        message.as_deref().unwrap_or_default(),
        state.intake.limits().runs.prompt_excerpt_chars.or_max(),
    );
    let (project_settings, project_mcp) = if review || held_to_reading {
        (false, false)
    } else {
        let project = harness::project_settings(
            &state,
            mission.operation_id.as_deref(),
            mission_id.as_str(),
            &working_directory,
            resume_mode == ExecutionMode::RemoteHands || resume_own_host,
        )
        .await;
        (project.load, project.mcp)
    };
    let (cache_lifetime, cache_ask) = medical::cache_for(
        &state,
        if review {
            crate::directorates::m::cache::CacheKind::Review
        } else if standing::of(&state, mission_id.as_str()).is_some() {
            crate::directorates::m::cache::CacheKind::Sleeper
        } else {
            crate::directorates::m::cache::CacheKind::Mission
        },
        None,
    );
    let resume_request = AgentResume {
        mission_id: mission.mission_id.clone(),
        run_id: run_id.clone(),
        message: message.clone(),
        working_directory: working_directory.clone(),
        // What the Agent works at now, not at the start: a lowered clearance reaches the harness
        // here, since each handler builds its tools from this request.
        clearance: if review {
            "desk".to_owned()
        } else if held_to_reading {
            READ_CLEARANCE.to_owned()
        } else {
            resume_agent.clearance.clone()
        },
        environment: environment.clone(),
        model: model.clone(),
        effort: effort.clone(),
        max_cost_micro_usd: medical::remaining_mission_cost(&state, &mission_id),
        project_settings,
        project_mcp,
        answer_only: review,
        assistant: None,
        // A role removed since the start leaves only the Agent's context.
        initial_context: {
            let mut context = standing_context(
                &resume_agent.context,
                mission
                    .role_id
                    .as_deref()
                    .and_then(|key| {
                        configured_agent_role(&state, mission.operation_id.as_deref(), key).ok()
                    })
                    .as_ref(),
            );
            if plan_stage {
                context.push(review::PLAN_CONTEXT.to_owned());
            }
            if deciding_stage {
                context.push(preflight::CONTEXT.to_owned());
            }
            context.extend(resumed_context);
            context.extend(withheld_notice);
            context
                .into_iter()
                .map(|text| tracker_secrets.redact(&text))
                .collect()
        },
        overlays: resumed_overlays,
        loadout: resumed_loadout,
        web: resumed_web,
        cache_lifetime,
    };
    let attachment = runner.as_ref().map(|_| RunnerAttachment {
        key: reattach.as_ref().map_or_else(
            || uuid::Uuid::new_v4().simple().to_string(),
            |report| report.key.clone(),
        ),
        detached: Arc::new(AtomicBool::new(false)),
    });
    let reach = recovery::reach_watch(&state, mission.operation_id.as_deref());
    #[cfg(feature = "publisher")]
    let raw_input = !in_process
        .as_ref()
        .is_some_and(|(_, handler)| matches!(handler.stdio(), Ok(HarnessStdio::Json)));
    let json = in_process
        .as_ref()
        .is_some_and(|(_, handler)| matches!(handler.stdio(), Ok(HarnessStdio::Json)));
    gate_start(&watchdog, resume_wrapped, json);
    let resumed = match (in_process, &runner, &attachment) {
        (Some((terminal, handler)), _, _) => {
            let terminal = terminal.build(
                &mission_id,
                &forward,
                &reach,
                &watchdog,
                #[cfg(feature = "cables-mcp")]
                cable.as_ref(),
            );
            #[cfg(feature = "publisher")]
            let terminal_handle = match &telemetry {
                Some(telemetry) => TerminalBridge::agent_terminal_with_watchdog_and_telemetry(
                    terminal,
                    telemetry.clone(),
                    watchdog.clone(),
                    raw_input,
                ),
                None => TerminalBridge::agent_terminal_with_watchdog(terminal, watchdog.clone()),
            };
            #[cfg(not(feature = "publisher"))]
            let terminal_handle =
                TerminalBridge::agent_terminal_with_watchdog(terminal, watchdog.clone());
            // An agent the Station serves from the Theater speaks through its link.
            #[cfg(feature = "cables-mcp")]
            let terminal_handle = match theater_mcp.as_ref().and_then(theater_mcp::Hands::served) {
                Some(link) => crate::station::served::ServedTerminal::wrap(terminal_handle, link),
                None => terminal_handle,
            };
            let deciding = attach::HubDecider::refusing(
                &state.hub,
                crate::directorates::section_00::hub::RunTarget::Mission {
                    operation: String::new(),
                    mission: mission_id.to_string(),
                },
            );
            #[cfg(feature = "cables-mcp")]
            let gate = theater_mcp.as_ref().and_then(theater_mcp::Hands::gate);
            #[cfg(not(feature = "cables-mcp"))]
            let gate = None;
            tokio::task::spawn_blocking(move || {
                let expected_run_id = resume_request.run_id.clone();
                let resumed = crate::station::acp::resume_gated(
                    handler,
                    terminal_handle,
                    resume_request,
                    Some(deciding),
                    gate,
                )
                .map_err(|error| error.to_string())?;
                let reported =
                    provider_id(resumed.session_id()).map_err(|error| error.to_string())?;
                if another_run(reported.as_ref(), &expected_run_id) {
                    let _ = resumed.close();
                    return Err(RESUME_NOT_RETAINED.to_owned());
                }
                Ok::<_, String>(resumed)
            })
            .await
        }
        (None, Some(link), Some(attachment)) => {
            let link = link.clone();
            let (provider, settings) = (
                handler_provider.clone(),
                resume_agent.handler_settings.clone(),
            );
            let key = attachment.key.clone();
            let run_attachment = RunnerAttachment {
                key: key.clone(),
                detached: attachment.detached.clone(),
            };
            #[cfg(feature = "cables-mcp")]
            let cables = cable_tunnel(&key, relayed.as_ref());
            #[cfg(not(feature = "cables-mcp"))]
            let cables = None;
            let reattaching = reattach.is_some();
            let mut resumed_over: Option<AcpRun> = None;
            let (worker_state, worker_mission) = (state.clone(), mission_id.clone());
            let worker_reach = reach.clone();
            tokio::task::spawn_blocking(move || {
                let expected_run_id = resume_request.run_id.clone();
                if !reattaching {
                    let (settings, told) = worker_state
                        .plugins
                        .settings_for_runner(&provider, &settings)?
                        .split();
                    let handler = HandlerSpec::new(provider, settings);
                    link.ensure()?;
                    verify_runner(&worker_state, &link)?;
                    let (report, started) = link.launch(
                        &key,
                        &handler,
                        Launch::Resume(resume_request),
                        cables.clone(),
                        &told,
                    )?;
                    record_runner_run(&worker_state, &worker_mission, &report);
                    if another_run(report.run_id.as_ref(), &expected_run_id) {
                        let _ = link.close_run(&key);
                        return Err(RESUME_NOT_RETAINED.to_owned());
                    }
                    resumed_over = Some(started);
                }
                let resumed = runner_run(
                    link,
                    &key,
                    Some(expected_run_id),
                    resumed_over,
                    &run_attachment,
                    worker_reach,
                    cables,
                );
                // A re-attached harness is still in its turn; the message is the next one.
                if reattaching && let Some(text) = message {
                    resumed
                        .send_message(AgentMessage { text })
                        .map_err(|error| error.to_string())?;
                }
                Ok::<_, String>(resumed)
            })
            .await
        }
        // A Run runs in this process or on a runner; nothing else builds a launch.
        _ => return Err(internal_error()),
    };
    let resumed = match resumed {
        Ok(Ok(resumed)) => resumed,
        failed => {
            credentials::release(&state, &mission_id);
            return Err(match failed {
                Err(error) => runtime_error(format!("AgentHandler resume worker failed: {error}")),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "Mission {mission_id:?}: the resume was refused");
                    provider_error(error)
                }
                Ok(Ok(_)) => internal_error(),
            });
        }
    };
    if runner.is_none() {
        log_harness_start(
            &format!("Mission {mission_id:?}"),
            "resumed",
            &handler_provider,
            &terminal_provider,
        );
    }
    let resumed = Arc::new(Mutex::new(resumed));
    #[cfg(feature = "publisher")]
    if !raw_input && let Some(telemetry) = &telemetry {
        telemetry.attach_terminal_target(Arc::new(crate::station::acp::MessageInput::new(
            resumed.clone(),
            typed_interrupt(&state, &mission_id),
        )));
    }
    // A Run this Station took up has a new gate channel. How the harness reaches it is fixed here,
    // from what the Run's operation takes with it; it is checked once the Run is being read, since
    // a runner's relay is answered by the Station only while the Station reads the Run.
    #[cfg(feature = "cables-mcp")]
    let gate_path = (reattach.is_some() || cable.is_some())
        .then(|| {
            cables_mcp.as_ref().map(|endpoint| {
                let (url, token) = (endpoint.url().to_owned(), endpoint.token().to_owned());
                match (&runner, &attachment, &cable) {
                    (Some(link), Some(attachment), _) => recovery::GatePath::Runner {
                        link: link.clone(),
                        key: attachment.key.clone(),
                    },
                    (_, _, Some(route)) => {
                        let open = forward
                            .lock()
                            .ok()
                            .and_then(|slot| slot.as_ref().map(|open| open.info().remote_port));
                        match open {
                            Some(port) => recovery::GatePath::Wrapped {
                                url,
                                token,
                                theater: route.transport.clone(),
                                port,
                                reopen: recovery::ForwardReopen {
                                    target: route.target.clone(),
                                    forward: forward.clone(),
                                },
                            },
                            None => recovery::GatePath::Down(
                                "the Cable forward to the Theater is not open".to_owned(),
                            ),
                        }
                    }
                    _ => recovery::GatePath::Local { url, token },
                }
            })
        })
        .flatten();
    // The runs lock orders this against a pump finishing the replaced Run: either the pump
    // took it first and the resume is refused, or the pump finds it is no longer the Mission's.
    let replaced = {
        let mut runs = state.runs.lock().map_err(|_| internal_error())?;
        let ended = old_run.as_ref().is_some_and(|old| {
            !runs
                .get(&mission_id)
                .is_some_and(|operation| Arc::ptr_eq(&operation.run, old))
        });
        (!ended).then(|| {
            runs.insert(
                mission_id.clone(),
                AgentOperation {
                    handler_provider: handler_provider.clone(),
                    terminal_provider: terminal_provider.clone(),
                    working_directory,
                    environment,
                    model,
                    effort,
                    cover: cover_audit,
                    safe_house,
                    run: resumed.clone(),
                    watchdog,
                    exposure,
                    gate: RunGate::default(),
                    run_id: Some(run_id.clone()),
                    clearance: launched_clearance.clone(),
                    resumed: true,
                    cache: Some(cache_ask),
                    runner: attachment,
                    reach,
                    _web_proxy: web_proxy,
                    #[cfg(feature = "cables-mcp")]
                    cables_mcp,
                    #[cfg(feature = "cables-mcp")]
                    _theater_mcp: theater_mcp,
                    #[cfg(feature = "publisher")]
                    telemetry: telemetry.clone(),
                },
            )
        })
    };
    let Some(replaced) = replaced else {
        stop_refused_resume(&state, &mission_id, resumed).await;
        return Err(conflict(
            "The Mission's Run ended while it was being resumed",
        ));
    };
    let working = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .transition(&mission_id, MissionState::Working);
    let working = match working {
        Ok(working) => working,
        Err(error) => {
            stop_refused_resume(&state, &mission_id, resumed).await;
            close_replaced(&mission_id, replaced).await;
            return Err(mission_error(error));
        }
    };
    #[cfg(feature = "cables-mcp")]
    if reattach.is_none() {
        record_configured_start(&state, &working, "cables", &resume_theater, cables_reason);
    }
    // Either write may find the Run is another Station's now, which has already stopped this
    // one: nothing goes on, and no pump is started.
    let held = sync_run_record(&state, &mission_id)
        && record_resumed_start(
            &state,
            &mission_id,
            &handler_provider,
            &run_id,
            resume_prompt,
            resumed_ran,
        );
    if !held {
        close_replaced(&mission_id, replaced).await;
        return Err(conflict(
            "the Run's Registry lease is no longer available to this Station",
        ));
    }
    if let Ok(mut missions) = state.missions.lock()
        && let Some(mut manifest) = missions.operation(&mission_id)
    {
        manifest.clearance = Some(launched_clearance.clone());
        if reattach.is_none() {
            manifest.history = history_after;
        }
        if let Some(digests) = resumed_digests {
            manifest.overlays = digests;
        }
        if let Some(on) = &resume_on {
            manifest.model = on.route.model.clone();
            manifest.effort = on.route.effort.clone();
            manifest.pool = on.route.pool.clone();
        }
        if let Err(error) = missions.set_operation(&mission_id, manifest) {
            tracing::error!(
                ?error,
                "Mission {mission_id:?} launch clearance not recorded"
            );
        }
    }
    recovery::record_launch(&state, &mission_id);
    #[cfg(feature = "publisher")]
    {
        refused.telemetry = None;
        if let Some(telemetry) = &telemetry {
            telemetry.publish_lifecycle("working");
        }
    }
    if let Some(text) = ledger_message.as_deref().filter(|text| !text.is_empty()) {
        state
            .ledgers
            .prompt(&state, &mission_id, Some(run_id.as_str()), text);
    }
    // A Station attaches to a runner's Run when it first reads it. That read returns no event, so
    // none is lost, and the relay has someone to ask by the time the pump starts.
    #[cfg(feature = "cables-mcp")]
    if matches!(gate_path, Some(recovery::GatePath::Runner { .. })) {
        let attaching = resumed.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(run) = attaching.lock() {
                let _ = run.next_event(0);
            }
        })
        .await;
    }
    #[cfg(feature = "cables-mcp")]
    let pumped = resumed.clone();
    spawn_event_pump(state.clone(), mission_id.clone(), resumed);
    close_replaced(&mission_id, replaced).await;
    // The Run goes on only when its gate answers. The Mission is Working and its pump runs, so a
    // check cut short leaves nothing half done, and a refusal gives the Run up as any loss does.
    #[cfg(feature = "cables-mcp")]
    if gate_path.is_some() {
        let check = recovery::GateCheck::new(&state, gate_path);
        // The timeline names the Run by its AI6 ID.
        let held = run_hold(&state, &mission_id)
            .map_or_else(|| run_id.as_str().to_owned(), |hold| hold.id);
        let (worker, id) = (state.clone(), mission_id.clone());
        let checked = tokio::task::spawn_blocking(move || {
            recovery::check_gate_after_reattach(&worker, &id, Some(&held), check)
        })
        .await
        .unwrap_or_else(|error| Err(format!("the gate check did not finish: {error}")));
        if let Err(cause) = checked {
            // The harness keeps running on its runner for the next run to end. A Run that
            // finished while it was checked is left as it ended.
            let (worker, id, reason) = (state.clone(), mission_id.clone(), cause.clone());
            let gave_up = tokio::task::spawn_blocking(move || {
                recovery::give_up_after_gate_check(&worker, &id, &pumped, &reason)
            })
            .await
            .unwrap_or(false);
            if gave_up {
                return Err(provider_error(cause));
            }
        }
    }
    // A Station that took up a running harness has not read its Agent's clearance since it was
    // launched, maybe long ago.
    if reattach.is_some() {
        let enforcing = state.clone();
        let _ = tokio::task::spawn_blocking(move || agents::enforce_clearances(&enforcing)).await;
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(StartedMission {
            mission: working,
            handler_provider,
            terminal_provider,
            provider_id: Some(run_id),
        }),
    ))
}

/// Publishes the Mission's state on the telemetry of a resume that returns without running: the
/// gateway shows a Run it hears of as working until told otherwise, and the resume binds the
/// Run before anything can refuse it. A resume that runs takes `telemetry` away.
#[cfg(feature = "publisher")]
struct RefusedResume {
    state: DaemonState,
    mission_id: String,
    telemetry: Option<Arc<RunTelemetry>>,
}

#[cfg(feature = "publisher")]
impl Drop for RefusedResume {
    fn drop(&mut self) {
        let Some(telemetry) = &self.telemetry else {
            return;
        };
        let mission_state = self
            .state
            .missions
            .lock()
            .ok()
            .and_then(|missions| Some(missions.get(&self.mission_id)?.state));
        if let Some(name) = mission_state.and_then(lifecycle_name) {
            telemetry.publish_lifecycle_for(name, held_reason(&self.state, &self.mission_id));
        }
    }
}

/// The lifecycle reason of a Mission that ended with its harness having refused calls.
#[cfg(feature = "publisher")]
pub(super) const DENIED_REASON: &str = "permission-denied";

/// Why a Mission an operator interrupted is blocked.
pub(super) const INTERRUPTED_REASON: &str = "interrupted";

/// Why a Mission is blocked after its harness was stopped for holding more than its Agent's
/// clearance now gives.
pub(crate) const CLEARANCE_REASON: &str = "clearance-lowered";

/// What a resume that names no message tells the Agent.
const RESUMED_MESSAGE: &str = "Carry on with the Mission from where it stopped.";

/// Why a resume is refused when the harness reports another Run than it was asked for.
pub(super) const RESUME_NOT_RETAINED: &str = "AgentHandler resume did not retain the provider ID";

/// Why a Mission is blocked after its harness turned out to have resumed another Run.
pub(super) const RESUME_REFUSED_REASON: &str = "resume-refused";

/// Whether a harness has reported a Run other than `expected`. Not having reported one is not
/// that: a harness may say nothing until it has read a message, so what it resumed is checked
/// again each time its Run is read, in the event pump.
pub(super) fn another_run(reported: Option<&RunId>, expected: &RunId) -> bool {
    reported.is_some_and(|reported| reported != expected)
}

/// Stops the harness of a Run a resume has replaced. Not before: a harness answers being
/// stopped with the end of its turn, which must not read as the Mission's. The resume stands
/// whatever this says, since its own harness already runs.
async fn close_replaced(mission_id: &str, replaced: Option<AgentOperation>) {
    let Some(replaced) = replaced else {
        return;
    };
    replaced.gate.close();
    let closed = tokio::task::spawn_blocking(move || {
        let run = replaced
            .run
            .lock()
            .map_err(|_| "Run lock was poisoned".to_owned())?;
        // A harness that already exited cannot be interrupted, and need not be.
        let _ = run.interrupt();
        run.close().map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())
    .and_then(|closed| closed);
    if let Err(error) = closed {
        tracing::warn!(%error, "Mission {mission_id:?}: the replaced harness was not closed");
    }
}

/// Stops the harness of a resume refused after it started, which leaves the Mission as it is.
async fn stop_refused_resume(
    state: &DaemonState,
    mission_id: &str,
    resumed: Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    if let Ok(mut runs) = state.runs.lock()
        && runs
            .get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, &resumed))
    {
        runs.remove(mission_id);
    }
    credentials::release(state, mission_id);
    let closed = tokio::task::spawn_blocking(move || {
        if let Ok(run) = resumed.lock() {
            let _ = run.close();
        }
    })
    .await;
    if let Err(error) = closed {
        tracing::warn!(%error, "Mission {mission_id:?}: the refused harness was not closed");
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;

    use super::super::*;

    use std::fs;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_lowered_clearance_stops_a_running_harness_and_a_resume_goes_on_under_it() {
        use crate::directorates::registry::clearance::ClearanceGrant;

        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n",
        );
        let mission = format!("clearance-fallen-{}", std::process::id());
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
        let live = |state: &DaemonState| state.runs.lock().unwrap().contains_key(&mission);
        assert!(live(&state));

        // What the Agent still holds stops nothing, nor does what cannot be read.
        agents::enforce_clearances(&state);
        assert!(live(&state), "the clearance it was launched at");
        let grants = root.path().join("registry/clearance-grants/G");
        fs::create_dir_all(&grants).unwrap();
        fs::write(grants.join("007.json"), "not a grant").unwrap();
        agents::enforce_clearances(&state);
        assert!(live(&state), "a failed read shows no lowered clearance");
        fs::remove_file(grants.join("007.json")).unwrap();

        // Lowered: the harness goes, the Mission waits and says why, and the stop is on record.
        let now = state.clock.now() as f64;
        state
            .intake
            .put_clearance_grant(&ClearanceGrant::lower("007", "G", "desk", "ops", now))
            .unwrap();
        agents::enforce_clearances(&state);
        assert!(!live(&state), "the harness was stopped");
        let blocked = state
            .missions
            .lock()
            .unwrap()
            .get(&mission)
            .cloned()
            .unwrap();
        assert_eq!(blocked.state, MissionState::Blocked);
        assert_eq!(blocked.blocked_reason.as_deref(), Some(CLEARANCE_REASON));
        assert!(
            state
                .intake
                .audit_records()
                .unwrap()
                .iter()
                .any(|record| record.action == "agent.clearance.stop"
                    && record.actor.starts_with("station:")
                    && record.target == format!("{mission}:field:desk")),
            "the stop is audited"
        );
        let mut said = None;
        tokio::time::timeout(Duration::from_secs(60), async {
            while said.is_none() {
                said = state
                    .events
                    .lock()
                    .unwrap()
                    .get(&mission)
                    .into_iter()
                    .flatten()
                    .rev()
                    .find(|event| event.kind == "blocked")
                    .and_then(|event| event.text.clone());
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the Mission's stream says why");
        assert!(said.unwrap().contains("fell from field to desk"));

        // A resume launches it under the new clearance, which the next round leaves alone.
        let _ = resume_mission(
            State(state.clone()),
            axum::extract::Path(mission.clone()),
            Json(ResumeMission {
                message: Some("carry on".to_owned()),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("resume failed: {:?}", error.1.0.error));
        let resumed = RECORDED_RESUMES
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|request| request.mission_id.as_str() == mission)
            .expect("the handler was resumed")
            .clearance
            .clone();
        assert_eq!(resumed, "desk");
        wait_for_state(&state, &mission, MissionState::Blocked).await;
        agents::enforce_clearances(&state);
        assert!(live(&state), "it now holds what its Agent may use");
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .operation(&mission)
                .unwrap()
                .clearance
                .as_deref(),
            Some("desk")
        );

        finalize_mission_resources(&state, &mission, true, false)
            .await
            .unwrap_or_else(|error| panic!("finalize failed: {:?}", error.1.0.error));
        state.stopping.store(true, Ordering::Release);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_retirement_stops_a_running_harness_like_a_lowered_clearance() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\nretire_on = \"2027-01-31\"\non_retire = \"desk\"\n",
        );
        let mission = format!("clearance-retired-{}", std::process::id());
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
        // Well before the date.
        state.clock = Clock(Arc::new(|| 1_700_000_000));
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
        agents::enforce_clearances(&state);
        assert!(state.runs.lock().unwrap().contains_key(&mission));

        // Past it.
        state.clock = Clock(Arc::new(|| 1_900_000_000));
        agents::enforce_clearances(&state);
        assert!(!state.runs.lock().unwrap().contains_key(&mission));
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get(&mission)
                .unwrap()
                .blocked_reason
                .as_deref(),
            Some(CLEARANCE_REASON)
        );
        state.stopping.store(true, Ordering::Release);
    }
}
