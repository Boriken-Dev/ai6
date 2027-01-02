//! Starting a Mission's Run.

use super::*;

pub(super) async fn start_mission(
    State(mut state): State<DaemonState>,
    axum::extract::Path(mission_id): axum::extract::Path<String>,
    Json(request): Json<StartMission>,
) -> Result<(StatusCode, Json<StartedMission>), ApiErrorResponse> {
    let mission = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .get(&mission_id)
        .cloned()
        .ok_or_else(|| mission_error(MissionError::NotFound))?;
    if mission.state != MissionState::Queued {
        return Err(conflict("Mission is not queued"));
    }
    let trial = mission.trial.as_ref();
    if trial.is_some()
        && (run_hold(&state, &mission_id).is_some()
            || recovery::predecessor(&state, &mission.mission_id).is_some())
    {
        return Err(unstartable(
            "a trial that already ran must be queued as a new trial",
        ));
    }
    check_decision_pause(&state, &mission)?;
    let agent_id = mission
        .agent_id
        .as_deref()
        .ok_or_else(|| configuration_error("Mission has no assigned Agent"))?;
    // An Agent the Operation does not have, as one not posted to it: no start would find one.
    // A roster is read at a poll: an Operation the Registry took a second ago may not be in this
    // one. The Mission fails only for what the source holds now, and waits, with the reason, when
    // that cannot be read.
    let agent = agent_after_reading(&mut state, &mission, agent_id, unstartable).await?;
    if medical::is_quarantined(&state, &agent.id, mission.operation_id.as_deref()) {
        return Err(conflict(&format!("Agent {:?} is quarantined", agent.id)));
    }
    if let Some(retired) = agents::retired(&state, &agent) {
        return Err(conflict(&retired));
    }
    if let Some(trial) = trial
        && !agent.has_role(&trial.role)
    {
        return Err(unstartable(format!(
            "Agent {agent_id:?} does not have the trial's role {:?}",
            trial.role
        )));
    }
    let role = mission
        .role_id
        .as_deref()
        .map(|key| configured_agent_role(&state, mission.operation_id.as_deref(), key))
        .transpose()
        .map_err(configuration_error)?;
    if let Some(role) = &role
        && !agent.has_role(&role.id)
    {
        // A Mission whose Agent lost its role is re-posted by the scheduler, never failed.
        return Err(conflict(&format!(
            "Agent {agent_id:?} does not have role {:?}",
            role.id
        )));
    }
    // A review reads one brief and answers: on this Station's own host only, in a directory
    // of its own, with no safe house, Cables, proposals, credentials or project settings.
    let review = vetting::is_review_mission(&mission);
    if review {
        vetting::check_reviewer(&state, &agent).map_err(configuration_error)?;
    }
    let _reservation = reserve_mission_start(&state, &mission, &agent)?;
    let (mut trial_area, made) = if let Some(trial) = trial {
        if !crate::directorates::section_00::agent::clearance_runs_commands(&agent.clearance) {
            return Err(unstartable("the trial route needs field clearance"));
        }
        vetting::check_reviewer(&state, &agent).map_err(configuration_error)?;
        let (worker, worker_mission, trial) = (state.clone(), mission.clone(), trial.clone());
        tokio::task::spawn_blocking(move || {
            let area = trials::area(&worker, &worker_mission, &trial)?;
            let made = ephemeral::prepare_with_workspace(
                &worker,
                &worker_mission,
                Some(area.path.clone()),
            )?
            .ok_or("a trial needs an ephemeral-container Theater bound to its Operation")?;
            Ok::<_, String>((Some(area), Some(made)))
        })
        .await
        .map_err(|error| runtime_error(format!("trial workspace worker failed: {error}")))?
        .map_err(unstartable)?
    } else if review {
        (None, None)
    } else {
        let (worker, worker_mission) = (state.clone(), mission.clone());
        let made =
            tokio::task::spawn_blocking(move || ephemeral::prepare(&worker, &worker_mission))
                .await
                .map_err(|error| runtime_error(format!("Theater maker worker failed: {error}")))?
                .map_err(configuration_error)?;
        (None, made)
    };
    let plan = if review {
        launch_plan_in(&state, None, Some(LOCAL_THEATER))
    } else {
        launch_plan_in(&state, mission.operation_id.as_deref(), made.as_deref())
    }
    .map_err(configuration_error)?;
    if trial.is_some() && (plan.own_host || plan.mode != ExecutionMode::Field) {
        return Err(unstartable(
            "the trial harness must run inside its container Theater",
        ));
    }
    if !agent.is_routed()
        && let Some(reason) = plan.refuses(agent.handler.as_deref())
    {
        return Err(configuration_error(reason));
    }
    if review && !(plan.mode == ExecutionMode::Field && plan.own_host) {
        return Err(configuration_error(
            "a review runs only on this Station's own host",
        ));
    }
    // The catalog entries the Run is handed: the ones its Mission is assigned.
    let loadouts = mission.loadouts.clone();
    // Before anything is opened for the Run: a Mission that cannot have what it is issued
    // waits with the reason, and an operator's fix lets it go on.
    let overlay_commands = !review
        && !review::in_plan_stage(&state, &mission)
        && crate::directorates::section_00::agent::clearance_runs_commands(&agent.clearance);
    let issued = if review || trial.is_some() {
        None
    } else {
        if let Err(reason) = credentials::loadout_ready(&state, &loadouts) {
            agents::note_waiting(&state, &mission, Some(reason.clone()));
            return Err(conflict(&reason));
        }
        let (worker, worker_loadouts, worker_operation) = (
            state.clone(),
            loadouts.clone(),
            mission.operation_id.clone(),
        );
        let mut worker_environment = credentials::run_environment(
            &state,
            &loadouts,
            mission.operation_id.as_deref(),
            &agent.env,
        );
        if plan.mode != ExecutionMode::Field || plan.own_host {
            credentials::with_own_path(&mut worker_environment);
        }
        let (worker_theater, here, harness_here) = (
            plan.theater_id.clone(),
            plan.mode == ExecutionMode::Field && plan.own_host,
            plan.mode == ExecutionMode::Field,
        );
        let prepared = tokio::task::spawn_blocking(move || {
            overlay_desk::prepare_for(
                &worker,
                &worker_loadouts,
                worker_operation.as_deref(),
                &worker_environment,
                &overlay_desk::Target {
                    theater: &worker_theater,
                    here,
                    harness_here,
                    commands: overlay_commands,
                },
            )
        })
        .await
        .map_err(|error| runtime_error(format!("overlay worker failed: {error}")))?;
        match prepared {
            Ok(prepared) => {
                if !agent.is_routed() && mission.waiting.is_some() {
                    agents::note_waiting(&state, &mission, None);
                }
                prepared
            }
            Err(reason) => {
                agents::note_waiting(&state, &mission, Some(reason.clone()));
                return Err(conflict(&reason));
            }
        }
    };
    let theater_id = plan.theater_id.clone();
    let runner = match plan.mode {
        ExecutionMode::Field => runner_link(&state, &theater_id).map_err(configuration_error)?,
        ExecutionMode::RemoteHands => None,
    };
    let remote_field = plan.mode == ExecutionMode::Field && !plan.own_host;
    let wrapped = remote_field && runner.is_none();
    let on_route = if agent.is_routed() {
        // The choice weighs each route's quota: read what the providers say now.
        let (reading, operation, routed) =
            (state.clone(), mission.operation_id.clone(), agent.clone());
        let _ = tokio::task::spawn_blocking(move || {
            routes::read_usage(&reading, operation.as_deref(), &routed);
        })
        .await;
        let hosted_by_runner = runner.is_some();
        let available = available_handlers(&state);
        let clearance = if review {
            "desk"
        } else {
            agent.clearance.as_str()
        };
        let place = routes::Place {
            refuses: &|route| {
                if trial.is_some_and(|trial| route.reference() != trial.route) {
                    return Some("the trial is pinned to another route".to_owned());
                }
                plan.refuses(Some(&route.handler)).or_else(|| {
                    (!hosted_by_runner && !available.contains(&route.handler)).then(|| {
                        format!(
                            "handler {:?} is not available on this Station",
                            route.handler
                        )
                    })
                })
            },
            clearance: (!hosted_by_runner).then_some(clearance),
            review,
            loadouts: &mission.loadouts,
            private: None,
        };
        match routes::choose_for_start(
            &state,
            mission.operation_id.as_deref(),
            &agent,
            &place,
            &mission_id,
        ) {
            Ok(on) => {
                if mission.waiting.is_some() {
                    agents::note_waiting(&state, &mission, None);
                }
                Some(on)
            }
            Err(reason) => {
                agents::note_waiting(&state, &mission, Some(reason.clone()));
                return Err(conflict(&reason));
            }
        }
    } else {
        if trial.is_some() {
            return Err(unstartable("the trial needs a configured Agent route"));
        }
        None
    };
    // What the Run is issued is known now: an overlay another one required may be private, which
    // the route choice could not see before it was fetched.
    if let Some(on) = on_route.as_ref().filter(|on| on.route.trains_on_input)
        && let Some((prepared, _)) = &issued
        && let Some(overlay) = prepared.private_overlay()
    {
        let reason = routes::private_overlay_refusal(&on.route, overlay);
        agents::note_waiting(&state, &mission, Some(reason.clone()));
        return Err(conflict(&reason));
    }
    let agent = match &on_route {
        Some(on) => agent.on_route(&on.route),
        None => agent,
    };
    let mut trying = on_route
        .as_ref()
        .map(|on| routes::Trying::new(&state, &mission_id, on));
    let handler_provider = agent
        .handler
        .clone()
        .ok_or_else(|| configuration_error(format!("Agent {agent_id:?} has no handler")))?;
    let handler_settings = agent.handler_settings.clone();
    let model = agent.model.clone();
    let effort = agent.effort.clone();
    let plan_stage = trial.is_none() && !review && review::in_plan_stage(&state, &mission);
    if plan_stage {
        let asked = state
            .plugins
            .handler_from_settings(&handler_provider, &handler_settings)
            .map_err(provider_error)?;
        if let Some(reason) =
            review::plan_stage_refusal(asked.as_ref(), plan.mode == ExecutionMode::RemoteHands)
        {
            agents::note_waiting(&state, &mission, Some(reason.clone()));
            return Err(conflict(&reason));
        }
    }
    // The one question a Source asks before the work: the Agent holds only what reads, as at a
    // plan stage, and is handed the brief once it has answered. A handler that cannot be held to
    // reading is not asked.
    let deciding_stage =
        trial.is_none() && !review && !plan_stage && preflight::in_deciding_stage(&mission) && {
            let asked = state
                .plugins
                .handler_from_settings(&handler_provider, &handler_settings)
                .map_err(provider_error)?;
            match preflight::reading_refusal(
                asked.as_ref(),
                plan.mode == ExecutionMode::RemoteHands,
            ) {
                None => true,
                Some(why) => {
                    preflight::dropped(&state, &mission_id, &why);
                    false
                }
            }
        };
    let held_to_reading = plan_stage || deciding_stage;
    // The Station loads the harness's providers only when it supervises the harness itself.
    let handler = match &runner {
        Some(_) => None,
        None => Some(
            state
                .plugins
                .handler_from_settings(&handler_provider, &agent.handler_settings)
                .map_err(provider_error)?,
        ),
    };
    // A harness this Station starts on its own host is looked for before it is started; one on
    // another host is that host's to find. A handler that cannot name its program is not looked.
    let program = match &handler {
        Some(handler) if !wrapped => handler.program().ok().flatten(),
        _ => None,
    };
    // What its Mission's loadouts hand the harness: refused here, with the reason, when the
    // handler cannot apply a part they do not accept as unenforced.
    let (run_loadout, ran_loadout, ask_servers) = if trial.is_some() {
        (trials::sandbox(), Vec::new(), false)
    } else if review || held_to_reading {
        (
            crate::directorates::section_00::loadout::RunLoadout::default(),
            Vec::new(),
            false,
        )
    } else {
        match loadout_run::issue(
            &state,
            &mission,
            &agent,
            plan.mode == ExecutionMode::RemoteHands,
            !wrapped,
            handler.as_deref(),
        ) {
            Ok(issued) => (issued.loadout, issued.ran, issued.ask_servers),
            Err(reason) => {
                agents::note_waiting(&state, &mission, Some(reason.clone()));
                return Err(conflict(&reason));
            }
        }
    };
    // A runner chooses the terminal itself and reports it once the harness starts; the
    // detached wrapper gives the harness no terminal.
    let terminal_provider = match &handler {
        None => runner
            .as_ref()
            .and_then(|link| link.terminal())
            .unwrap_or(DEFAULT_TERMINAL)
            .to_owned(),
        Some(_) if wrapped => crate::station::detached::TERMINAL.to_owned(),
        Some(handler) => {
            let stdio = handler.stdio().map_err(|error| {
                provider_error(format!(
                    "handler `{handler_provider}` did not declare its harness's stdio: {error}"
                ))
            })?;
            station_terminal(&state, stdio).map_err(configuration_error)?
        }
    };
    #[cfg(feature = "publisher")]
    let telemetry = state.publisher.as_ref().and_then(|publisher| {
        mission
            .operation_id
            .as_ref()
            .map(|operation_id| publisher.run(operation_id.clone(), mission.mission_id.clone()))
    });
    let watchdog = Watchdog::with_config(agent.limits.apply_to(&state.watchdog));
    let in_process = match handler {
        None => None,
        Some(handler) => Some((
            harness_terminal(&state, &theater_id, wrapped, &terminal_provider)?,
            handler,
        )),
    };
    let roster = state.roster.clone();
    let plugins = state.plugins.clone();
    let operation_id = mission.operation_id.clone();
    let requested_directory = request.working_directory.clone();
    let area_mission = mission.clone();
    let remote_hands = plan.mode == ExecutionMode::RemoteHands;
    let (area_theater, area_root) = (theater_id.clone(), plan.root.clone());
    // On this host, a root is only set for an Operation with no checkout of its own.
    let own_host_workdir = plan.own_host && plan.root.is_some() && !remote_hands && !remote_field;
    // An earlier run another Station recorded, when this Station holds none of its own.
    let earlier = match run_hold(&state, &mission_id) {
        Some(_) => None,
        None => recovery::predecessor(&state, &mission.mission_id),
    };
    // A lost run's checkpoint, when there is no safe house here to continue in.
    let checkpoint = earlier
        .as_ref()
        .filter(|record| record.status == RunStatus::Lost && mission.safe_house.is_none())
        .and_then(|record| record.checkpoint.clone());
    let area_checkpoint = checkpoint.clone();
    let roll_over = standing::of(&state, &mission_id).is_some();
    let area_state = state.station.state_dir();
    let area_owner = state.clone();
    let area = tokio::task::spawn_blocking(move || {
        let state_dir = area_state.map_err(|error| AreaError::from(error.to_string()))?;
        if let Some(mut area) = trial_area.take() {
            area.path = trials::CONTAINER_WORKSPACE.to_owned();
            Ok(area)
        } else if remote_hands {
            remote_hands_area(requested_directory.as_deref(), &area_mission, &state_dir)
                .map_err(AreaError::from)
        } else if remote_field || own_host_workdir {
            theater_area(
                requested_directory.as_deref(),
                area_root.as_deref(),
                &area_theater,
            )
            .map_err(AreaError::from)
        } else if review {
            vetting::review_area(&state_dir).map_err(AreaError::from)
        } else {
            // A checkpoint kept at another Station is fetched through a pipe made for this call.
            let (area_checkpoint, lend) =
                super::sharing::fetchable(&area_owner, operation_id.as_deref(), area_checkpoint)
                    .map_err(AreaError::from)?;
            let area = resolve_working_area(
                &roster,
                &plugins,
                operation_id.as_deref(),
                requested_directory.as_deref(),
                Some(&state_dir),
                &area_mission,
                area_checkpoint,
                roll_over,
            );
            match lend {
                Some(lend) => area.map_err(|error| error.told(|why| lend.said(why))),
                None => area,
            }
        }
    })
    .await
    .map_err(|error| runtime_error(format!("working-area worker failed: {error}")))??;
    let area = WorkingArea {
        safe_house: area.safe_house.map(|house| {
            let line = state.intake.limits().timeline.text_bytes;
            house
                .rollover_within(state.station.limits().safehouses.rollover_reason_chars)
                .stale_base_said(|why| crate::directorates::m::review::one_line(why, line))
        }),
        ..area
    };
    let workspace = workspace_notes::notes_of(area.safe_house.as_ref());
    workspace_notes::tell(&state, &mission, &workspace);
    let cover_audit = if trial.is_some() {
        None
    } else {
        station_cover_audit(
            &state.roster,
            mission.operation_id.as_deref(),
            area.safe_house.as_ref(),
        )
        .map_err(configuration_error)?
    };
    // What is the same for every Run of this Agent and role comes first, so the prompt a harness
    // is given begins with text that does not change from Run to Run; the Run's own part follows.
    let mut stable_context = standing_context(&agent.context, role.as_ref());
    let mut initial_context: Vec<String> = Vec::new();
    initial_context.extend(workspace_notes::told_of_base(
        &workspace,
        state.clock.now() as f64,
    ));
    if plan_stage {
        initial_context.push(review::PLAN_CONTEXT.to_owned());
    }
    if deciding_stage {
        initial_context.push(preflight::CONTEXT.to_owned());
    }
    if run_hold(&state, &mission_id).is_some() {
        initial_context.push(
            "This Mission continues an earlier run that stopped before finishing. \
             Its work is in your working directory: inspect it, then continue the task."
                .to_owned(),
        );
    } else if let Some(lost) = earlier
        .as_ref()
        .filter(|record| record.status == RunStatus::Lost)
    {
        let isolated = area.safe_house.as_ref().filter(|house| house.is_isolated());
        // Only a provider with history starts from a checkpoint.
        let work = if checkpoint.is_some() && isolated.is_some_and(|house| house.supports_history())
        {
            recovery::WorkFrom::Checkpoint
        } else if (isolated.is_some() && mission.safe_house.as_ref().is_some_and(|r| r.kept))
            || (isolated.is_none()
                && lost.theater.as_deref() == Some(theater_id.as_str())
                && (theater_id != LOCAL_THEATER || lost.station == state.station_id)
                && lost
                    .launch
                    .as_ref()
                    .is_some_and(|launch| launch.working_directory == area.path))
        {
            // The safe house this Station kept for it, or the Theater directory it worked in.
            recovery::WorkFrom::Place
        } else {
            recovery::WorkFrom::Nothing
        };
        initial_context.push(recovery::hand_off(lost, work));
    }
    initial_context.extend(request.initial_context);
    let mut configured = credentials::run_environment(
        &state,
        &loadouts,
        mission.operation_id.as_deref(),
        &agent.env,
    );
    // An Agent that sets no PATH finds, on this machine, what the Station found when it seeded it.
    if !remote_field {
        credentials::with_own_path(&mut configured);
    }
    let mut environment = if trial.is_some() {
        trials::environment(configured)
    } else if review {
        vetting::review_environment(&configured)
    } else {
        configured
    };
    // A route's values are how it reaches its model, which a review keeps too.
    if let Some(on) = &on_route {
        environment.extend(
            on.route
                .env
                .values()
                .iter()
                .filter(|(name, _)| {
                    trial.is_none() || trials::route_environment(&handler_provider, name)
                })
                .map(|(name, value)| (name.clone(), value.clone())),
        );
    }
    if !review && trial.is_none() {
        environment.extend(requested_environment(request.environment));
    }
    if let Some(trial) = trial {
        environment.insert(
            "AI6_TRIAL_MAX_TURNS".to_owned(),
            trial.budget.turns.to_string(),
        );
    }
    credentials::withhold_tracker_environment(&state, &mut environment);
    // The session variables are the base environment the overlays are applied to.
    session_variables::provide_session(
        &mut environment,
        &session_variables::Session {
            handler: &handler_provider,
            model: model.as_deref(),
            project_root: Some(&area.path),
        },
    );
    // Before what is the Station's to set, which an overlay's environment does not override.
    let mut issued_overlays = crate::directorates::section_00::agent::RunOverlays::default();
    let mut issued_digests = Vec::new();
    let mut issued_knowledge = crate::station::overlays::RunKnowledge::default();
    let mut theater_environment = None;
    if let Some((issued, fit)) = issued {
        let (worker_environment, worker_handler, worker_directory, worker_mission) = (
            environment.clone(),
            handler_provider.clone(),
            area.path.clone(),
            mission_id.clone(),
        );
        let keeper = state.station.overlay_keeper.clone();
        let delivered = tokio::task::spawn_blocking(move || {
            issued.deliver(
                &fit,
                crate::station::overlays::RunFacts {
                    environment: worker_environment,
                    handler: &worker_handler,
                    working_directory: &worker_directory,
                    key: &worker_mission,
                },
                &keeper,
            )
        })
        .await
        .map_err(|error| runtime_error(format!("overlay worker failed: {error}")))?;
        let delivered = match delivered {
            Ok(delivered) => delivered,
            Err(reason) => {
                return Err(
                    start_failure(&state, &mission_id, reason, area.safe_house.clone()).await,
                );
            }
        };
        overlay_desk::report(
            &state,
            mission_id.as_str(),
            mission.operation_id.as_deref(),
            &delivered,
        );
        environment = delivered.environment;
        theater_environment = delivered.theater_environment;
        stable_context.extend(delivered.context);
        issued_overlays = delivered.overlays;
        issued_digests = delivered.digests;
        issued_knowledge = delivered.knowledge;
    }
    credentials::withhold_tracker_environment(&state, &mut environment);
    if let Some(environment) = theater_environment.as_mut() {
        credentials::withhold_tracker_environment(&state, environment);
    }
    if !review
        && let Some(briefing) = configure_station_cover(
            &state.roster,
            mission.operation_id.as_deref(),
            &agent.id,
            model.as_deref().unwrap_or_default(),
            &mut environment,
        )
        .map_err(configuration_error)?
    {
        initial_context.push(briefing);
    }
    if let Some(refusal) = program.as_deref().and_then(|program| {
        crate::directorates::section_00::programs::missing_program(&agent.id, program, &environment)
    }) {
        // Setup that is not complete: the Mission waits with the reason until a person puts it right.
        agents::note_waiting(&state, &mission, Some(refusal.clone()));
        return Err(needs_a_person(
            start_failure(&state, &mission_id, refusal, area.safe_house.clone()).await,
        ));
    }
    let exposure = medical::open_gate(&state, &mission);
    // A standing Sleeper's window may take up the Run its last run left, and is told what its
    // source issue gained since the last window that ended done. Those comments are other people's
    // text, so the gate knows of them before anything of this Run is issued through it.
    let window_run = standing::of(&state, mission_id.as_str());
    #[cfg(feature = "cables-mcp")]
    let window_delta = window_run
        .as_ref()
        .and_then(|_| window_delta::of(&state, mission_id.as_str()));
    #[cfg(feature = "cables-mcp")]
    for source in window_delta.iter().flat_map(|delta| &delta.exposures) {
        exposure.mark(source, state.clock.now() as f64);
    }
    let restrictions: Vec<Restriction> = exposure.policy().restrictions().collect();
    #[cfg(feature = "cables-mcp")]
    let cables_reason = optional_cables_reason(&state, &theater_id, wrapped);
    #[cfg(feature = "cables-mcp")]
    let mut cables_mcp = if let Some(operation_id) = mission
        .operation_id
        .as_deref()
        .filter(|_| !review && trial.is_none() && cables_reason.is_none())
    {
        let theater = state
            .roster
            .operation(operation_id)
            .ok()
            .and_then(|operation| operation.theater.clone());
        let endpoint = cables_mcp::Endpoint::start_with_exposure(
            state.cables.clone(),
            CablePrincipal::try_new(
                agent.id.clone(),
                operation_id.to_owned(),
                theater,
                state.station_id.clone(),
                None,
                Some(mission.mission_id.to_string()),
            )
            .map_err(|_| runtime_error("Cable Mission identity is invalid"))?,
            state.intake.clone(),
            agent.clearance == "00",
            exposure.clone(),
        )
        .await
        .map_err(|error| runtime_error(format!("Cable MCP listener failed: {error}")))?;
        endpoint.open_green_ink(green_ink::Desk::new(state.clone()));
        endpoint.open_issue_tools(issues::IssueDesk::new(state.clone()));
        // A `field` or `00` Run is given the tools to ask for a secret; a `desk` Run, and one held
        // to reading, gets none.
        if secret_prompts::gets_secret_tools(&agent.clearance, held_to_reading)
            && let Some(desk) = secret_prompts::desk_for(
                &state,
                secret_prompts::RunFacts {
                    operation: operation_id.to_owned(),
                    mission: mission.mission_id.to_string(),
                    agent: agent.id.clone(),
                    directory: std::path::PathBuf::from(&area.path),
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
            reports::ReportDesk::new(state.clone()).with_knowledge(issued_knowledge),
        );
        if let Some(role) = mission.role_id.as_deref() {
            endpoint.set_mission_role(role);
        }
        endpoint.add_environment(&mut environment);
        gate_environment(&state, &mut environment);
        // Nothing for a Run held to its plan, whose one tool says what it is for.
        if !plan_stage {
            stable_context.insert(0, cables_mcp::instructions(endpoint.groups().await));
        }
        endpoint.instructions_come_with_the_context();
        Some(endpoint)
    } else {
        None
    };
    let forward = Arc::new(Mutex::new(None));
    #[cfg(feature = "cables-mcp")]
    let cable = if wrapped {
        route_cables(
            &state,
            &theater_id,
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
    #[cfg(feature = "cables-mcp")]
    let theater_mcp = if remote_hands {
        let (endpoint, instructions) = start_theater_tools(
            &state,
            &theater_id,
            plan.root.as_deref(),
            &mut environment,
            (&mission, &agent.id),
            theater_environment.take(),
            {
                // A Run with no command reads under its working directory only.
                let desk = review
                    || held_to_reading
                    || matches!(agent.clearance.as_str(), "desk" | "read");
                (theater_mcp::OwnWay::of(&handler_provider, desk), desk)
            },
        )
        .await
        .map_err(configuration_error)?;
        stable_context.extend(instructions);
        Some(endpoint)
    } else {
        None
    };
    #[cfg(not(feature = "cables-mcp"))]
    if remote_hands {
        return Err(configuration_error(
            "this build has no Theater tools, which remote-hands mode needs",
        ));
    }
    // Only the Theater tools hand the overlays' environment to commands.
    #[cfg(not(feature = "cables-mcp"))]
    drop(theater_environment);
    #[cfg(not(feature = "cables-mcp"))]
    drop(issued_knowledge);
    let working_directory = area.path.clone();
    // Leased last, so every failure after it goes through `start_failure`, which revokes.
    let site = accounts::Site {
        resuming: false,
        on_station: remote_hands || plan.own_host,
    };
    let issued = if review {
        // A review authenticates to its model with what its Agent's own environment carries.
        moved_requests::check_review(&state, &agent, &mission.loadouts, &environment)
            .map(|()| Vec::new())
    } else {
        credentials::issue(
            &state,
            &mission,
            &agent,
            on_route.as_ref(),
            &exposure,
            site,
            &mut environment,
        )
    };
    match issued {
        // The Run is told what the exposure policy took from it, so a push or a write that
        // needs it is reported as failed, never as done.
        Ok(withheld) => initial_context.extend(credentials::withheld_notice(&withheld)),
        Err(error) => {
            // The lease names what it could not get: the Mission waits with that reason.
            agents::note_waiting(&state, &mission, Some(error.clone()));
            return Err(start_failure(&state, &mission_id, error, area.safe_house.clone()).await);
        }
    }
    // With the environment the harness gets, secrets and all.
    if ask_servers
        && let Err(reason) = mcp_server::check_run(
            &state,
            &mission_id,
            &run_loadout,
            &environment,
            &working_directory,
        )
        .await
    {
        return Err(start_failure(&state, &mission_id, reason, area.safe_house.clone()).await);
    }
    // A Mission started again (a later run) keeps the lease of the run it replaces
    // until the new Run is recorded.
    let previous_hold = run_hold(&state, &mission_id);
    // Recorded before the harness starts, so a Station that dies while it starts can find it.
    let runner_key = runner
        .as_ref()
        .map(|_| uuid::Uuid::new_v4().simple().to_string());
    let launch_clearance = if review {
        "desk".to_owned()
    } else if held_to_reading {
        READ_CLEARANCE.to_owned()
    } else {
        agent.clearance.clone()
    };
    let operation = LaunchManifest {
        handler_provider: handler_provider.clone(),
        terminal_provider: terminal_provider.clone(),
        working_directory: working_directory.clone(),
        model: model.clone(),
        effort: effort.clone(),
        pool: agent.pool.clone(),
        cover: cover_audit.clone(),
        station_id: Some(state.station_id.clone()),
        theater_id: Some(theater_id.clone()),
        mode: plan.mode,
        run: previous_hold.clone(),
        runner: runner_key.clone(),
        clearance: Some(launch_clearance.clone()),
        overlays: issued_digests,
        history: accounts::history_directory(
            &state,
            &handler_provider,
            &environment,
            site.on_station,
        ),
    };
    let persisted = state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .set_operation(&mission_id, operation);
    if let Err(error) = persisted {
        return Err(start_failure(
            &state,
            &mission_id,
            format!("{error:?}"),
            area.safe_house.clone(),
        )
        .await);
    }
    #[cfg(feature = "publisher")]
    if let Some(telemetry) = &telemetry {
        telemetry.set_mission_publication(MissionPublication {
            name: mission.name.clone(),
            prompt: mission.prompt.clone(),
            agent_id: Some(agent.id.clone()),
            role_id: mission.role_id.clone(),
            handler_provider: handler_provider.clone(),
            terminal_provider: terminal_provider.clone(),
            working_directory: working_directory.clone(),
            model: model.clone(),
            effort: effort.clone(),
            environment_keys: environment.keys().cloned().collect(),
            station_id: state.station_id.clone(),
            theater_id: Some(theater_id.clone()),
            mode: plan.mode,
            provenance: mission.provenance.clone(),
        });
    }
    // A review's directory is new and empty: there are no project settings to decide on.
    let (project_settings, project_mcp) = if review || held_to_reading || trial.is_some() {
        (false, false)
    } else {
        let project = harness::project_settings(
            &state,
            mission.operation_id.as_deref(),
            mission_id.as_str(),
            &working_directory,
            remote_hands || plan.own_host,
        )
        .await;
        (project.load, project.mcp)
    };
    // A conversation that has taken in as much as the Station lets one hold starts a fresh
    // session; the last run's own account of what it did goes with it as the summary.
    let grown = window_run
        .as_ref()
        .filter(|run| run.resume)
        .zip(earlier.as_ref())
        .and_then(|(_, last)| {
            let routed = state
                .roster
                .agent(mission.operation_id.as_deref(), &agent.id)
                .ok()?;
            let limit = compaction::threshold(
                &state.station.limits().harness,
                compaction::smallest_cap(&routed),
            )?;
            let size = compaction::chain_tokens(
                &state,
                mission.operation_id.as_deref(),
                mission_id.as_str(),
                last,
            );
            (size >= limit).then_some((size, limit))
        });
    // A grown conversation is compacted in the Run it resumes, unless the Station is set to
    // start a fresh one.
    let shorten_first = grown.filter(|_| {
        state.station.limits().harness.compaction != crate::station::limits::CompactionMode::Fresh
    });
    let resume_from = window_run.as_ref().and_then(|run| {
        standing::resume_from(
            &state,
            (mission.operation_id.as_deref(), mission_id.as_str()),
            run,
            earlier.as_ref(),
            (
                &handler_provider,
                mission.resume_refused.is_some(),
                mission.after_failure,
            ),
            (
                if shorten_first.is_some() { None } else { grown },
                remote_hands,
            ),
        )
    });
    let shorten_first = shorten_first.filter(|_| resume_from.is_some());
    // A Run that starts over from an earlier one, and does not take up that one's own session,
    // starts from the Mission's ledger as well as the note.
    let mut seed_ledger = None;
    let mut seed_compact = None;
    // A Run of this Station that a limit or a hand-off replaces is still held here when the next
    // one starts, so it is no `earlier` record; its account is the one that took the transcript.
    let held_run = run_hold(&state, &mission_id).filter(|_| window_run.is_none());
    if (earlier.is_some() || held_run.is_some()) && resume_from.is_none() {
        let can_compact =
            compaction::declared(&state, &handler_provider, Some(&handler_settings)).compact;
        let earlier_account = earlier
            .as_ref()
            .and_then(|record| record.account.clone())
            .or_else(|| {
                let hold = held_run.as_ref()?;
                state.intake.run(&hold.id).ok().flatten()?.account
            });
        let placement = ledger::Placement {
            wrapped,
            remote_hands,
            own_home: accounts::takes_transcript(
                &state,
                mission_id.as_str(),
                earlier_account.as_ref(),
            ),
        };
        let started = ledger::new_run_start(
            &state,
            mission.operation_id.as_deref(),
            mission_id.as_str(),
            &handler_provider,
            (placement, can_compact),
        );
        initial_context.extend(started.context);
        seed_ledger = started.ledger;
        seed_compact = started.compact;
    }
    let filled = standing::filled_window(earlier.as_ref());
    if (grown.is_some() || filled)
        && let Some(last) = earlier.as_ref()
        && resume_from.is_none()
        && !last.recent.is_empty()
    {
        let lines: Vec<String> = last.recent.iter().map(|line| format!("- {line}")).collect();
        let why = match grown {
            Some((size, _)) => format!("reached {size} tokens"),
            None => "filled its model's context window".to_owned(),
        };
        initial_context.push(format!(
            "Your earlier session {why} and was compacted into this one. What it last did, oldest first:\n{}",
            lines.join("\n")
        ));
    }
    // The Cables that waited for this Agent while it had no Run, now that it has one that
    // can answer them.
    #[cfg(feature = "cables-mcp")]
    if cables_mcp.is_some()
        && let Some(operation_id) = mission.operation_id.clone()
    {
        let (waiting, agent_id, exposed) = (state.clone(), agent.id.clone(), exposure.clone());
        if let Ok(Some(text)) = tokio::task::spawn_blocking(move || {
            cable_wakes::brief(&waiting, &agent_id, &operation_id, &exposed)
        })
        .await
        {
            initial_context.push(text);
        }
    }
    #[cfg(feature = "cables-mcp")]
    let comments_through = match window_delta {
        Some(delta) => {
            initial_context.extend(delta.text);
            delta.through
        }
        None => None,
    };
    #[cfg(not(feature = "cables-mcp"))]
    let comments_through: Option<String> = None;
    let tracker_secrets = credentials::tracker_secrets(&state, |name| std::env::var(name).ok());
    let task = if deciding_stage {
        tracker_secrets.redact(&preflight::prompt(&state, &mission))
    } else {
        tracker_secrets.redact(&mission.task())
    };
    issued_overlays.routing_after = Some(stable_context.len() as u64);
    let mut initial_context = {
        stable_context.extend(initial_context);
        stable_context
    };
    for text in &mut initial_context {
        *text = tracker_secrets.redact(text);
    }
    let prompt_record = PromptRecord::new(
        &task,
        state.intake.limits().runs.prompt_excerpt_chars.or_max(),
    );
    let resumed_from = resume_from.as_ref().map(|id| id.as_str().to_owned());
    // What its web tools may reach: the Operation's, narrowed by its brief; none for a review,
    // a plan stage or a trial.
    let run_web = if trial.is_some() || review || held_to_reading {
        Default::default()
    } else {
        web_run::for_launch(&state, mission_id.as_str(), mission.operation_id.as_deref())
    };
    // Its web tools go through a proxy of its own when its harness is on this host.
    let web_proxy = web_run::start_proxy(
        &state,
        &handler_provider,
        !remote_field,
        &run_web,
        &mut environment,
        (mission_id.as_str(), mission.operation_id.as_deref()),
    )
    .await
    .map_err(configuration_error)?;
    let (cache_lifetime, cache_ask) = medical::cache_for(
        &state,
        if review {
            crate::directorates::m::cache::CacheKind::Review
        } else if window_run.is_some() {
            crate::directorates::m::cache::CacheKind::Sleeper
        } else {
            crate::directorates::m::cache::CacheKind::Mission
        },
        None,
    );
    let mut start_request = AgentStart {
        mission_id: mission.mission_id,
        agent_id: agent.id,
        prompt: task,
        initial_context,
        working_directory: working_directory.clone(),
        clearance: launch_clearance.clone(),
        environment: environment.clone(),
        model: model.clone(),
        effort: effort.clone(),
        max_cost_micro_usd: match &trial {
            Some(trial) => Some(trial.budget.estimate_micro_usd).filter(|micro| *micro > 0),
            None => medical::remaining_mission_cost(&state, &mission_id),
        },
        project_settings,
        project_mcp,
        answer_only: review,
        assistant: None,
        overlays: issued_overlays,
        loadout: run_loadout,
        web: run_web,
        ledger: seed_ledger,
        cache_lifetime,
    };
    let resuming = resume_from.is_some();
    let ledger_prompt = start_request.prompt.clone();
    // A Run seeded from a ledger that did not fit its window starts with no brief and is
    // compacted first; its brief is sent once the conversation has been shortened.
    let window_task = shorten_first.map(|_| start_request.prompt.clone());
    let seed_task = seed_compact.map(|_| start_request.prompt.clone());
    if seed_compact.is_some() {
        start_request.prompt.clear();
    }
    let launch = match resume_from {
        Some(run_id) => {
            let mut request = standing::resume_request(start_request, run_id);
            // Its brief is sent once the conversation has been shortened.
            if shorten_first.is_some() {
                request.message = None;
            }
            Launch::Resume(request)
        }
        None => Launch::Start(start_request),
    };
    let attachment = runner_key.clone().map(|key| RunnerAttachment {
        key,
        detached: Arc::new(AtomicBool::new(false)),
    });
    let reach = recovery::reach_watch(&state, mission.operation_id.as_deref());
    // The lost run's harness, if its runner kept it, must not work beside this one.
    let stale_runner_run = earlier
        .as_ref()
        .filter(|record| {
            record.status == RunStatus::Lost && record.theater.as_deref() == Some(&theater_id)
        })
        .and_then(|record| record.launch.as_ref()?.runner.clone());
    #[cfg(feature = "publisher")]
    let raw_input = !in_process
        .as_ref()
        .is_some_and(|(_, handler)| matches!(handler.stdio(), Ok(HarnessStdio::Json)));
    let json = in_process
        .as_ref()
        .is_some_and(|(_, handler)| matches!(handler.stdio(), Ok(HarnessStdio::Json)));
    gate_start(&watchdog, wrapped, json);
    let started = match (in_process, &runner, &attachment) {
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
            // A harness whose own tools are taken over gets its first message once the hook is in force.
            #[cfg(feature = "cables-mcp")]
            let gate = theater_mcp.as_ref().and_then(theater_mcp::Hands::gate);
            #[cfg(not(feature = "cables-mcp"))]
            let gate = None;
            tokio::task::spawn_blocking(move || {
                match launch {
                    Launch::Start(request) => crate::station::acp::start_gated(
                        handler,
                        terminal_handle,
                        request,
                        Some(deciding),
                        gate,
                    ),
                    Launch::Resume(request) => crate::station::acp::resume_gated(
                        handler,
                        terminal_handle,
                        request,
                        Some(deciding),
                        gate,
                    ),
                }
                .map_err(|error| error.to_string())
            })
            .await
        }
        (None, Some(link), Some(attachment)) => {
            let link = link.clone();
            let (provider, settings) = (handler_provider.clone(), handler_settings.clone());
            let key = attachment.key.clone();
            let run_attachment = RunnerAttachment {
                key: key.clone(),
                detached: attachment.detached.clone(),
            };
            #[cfg(feature = "cables-mcp")]
            let cables = cable_tunnel(&key, relayed.as_ref());
            #[cfg(not(feature = "cables-mcp"))]
            let cables = None;
            let (worker_state, worker_mission) = (state.clone(), mission_id.clone());
            let worker_reach = reach.clone();
            tokio::task::spawn_blocking(move || {
                let (settings, told) = worker_state
                    .plugins
                    .settings_for_runner(&provider, &settings)?
                    .split();
                let handler = HandlerSpec::new(provider, settings);
                link.ensure()?;
                verify_runner(&worker_state, &link)?;
                if let Some(stale) = stale_runner_run {
                    let _ = link.close_run(&stale);
                }
                let (report, started) =
                    link.launch(&key, &handler, launch, cables.clone(), &told)?;
                record_runner_run(&worker_state, &worker_mission, &report);
                Ok(runner_run(
                    link,
                    &key,
                    report.run_id,
                    Some(started),
                    &run_attachment,
                    worker_reach,
                    cables,
                ))
            })
            .await
        }
        // A Run runs in this process or on a runner; nothing else builds a launch.
        _ => return Err(internal_error()),
    };
    let started = match started {
        Ok(started) => started,
        Err(error) => {
            return Err(start_failure(
                &state,
                &mission_id,
                format!("AgentHandler start worker failed: {error}"),
                area.safe_house.clone(),
            )
            .await);
        }
    };
    let run = match started {
        Ok(run) => run,
        Err(error) => {
            if resuming {
                standing::resume_refused(&state, &mission_id, &error);
            }
            return Err(start_failure(&state, &mission_id, error, area.safe_house.clone()).await);
        }
    };
    let mut compacted_to = None;
    let run = match (shorten_first.zip(window_task), seed_compact.zip(seed_task)) {
        (None, Some((size_limit, task))) => {
            let at = (mission.operation_id.as_deref(), mission_id.as_str());
            let declared = compaction::declared(&state, &handler_provider, Some(&handler_settings));
            match standing::shorten_seeded(&state, run, at, size_limit, declared, task).await {
                Ok((run, left)) => {
                    compacted_to = left;
                    run
                }
                Err(reason) => {
                    return Err(start_failure(
                        &state,
                        &mission_id,
                        format!("the seeded conversation could not be shortened: {reason}"),
                        area.safe_house.clone(),
                    )
                    .await);
                }
            }
        }
        (Some((grown, task)), _) => {
            let notes = earlier
                .as_ref()
                .map(|last| last.recent.clone())
                .unwrap_or_default();
            let window = window_run.as_ref().map_or("", |run| run.window.as_str());
            match standing::shorten_resumed(
                &state,
                run,
                (mission.operation_id.as_deref(), mission_id.as_str(), window),
                grown,
                compaction::declared(&state, &handler_provider, Some(&handler_settings)),
                task,
                notes,
            )
            .await
            {
                Ok((run, left)) => {
                    compacted_to = Some(left);
                    run
                }
                Err(reason) => {
                    standing::resume_refused(&state, &mission_id, &reason);
                    return Err(start_failure(
                        &state,
                        &mission_id,
                        format!(
                            "the grown conversation could not be shortened in its session: {reason}"
                        ),
                        area.safe_house.clone(),
                    )
                    .await);
                }
            }
        }
        (None, None) => run,
    };
    if runner.is_none() {
        log_harness_start(
            &format!("Mission {mission_id:?}"),
            "started",
            &handler_provider,
            &terminal_provider,
        );
    }
    let identity = tokio::task::spawn_blocking(move || {
        let run_id = provider_id(run.session_id());
        (run, run_id)
    })
    .await;
    let (run, run_id) = match identity {
        Ok(identity) => identity,
        Err(error) => {
            return Err(start_failure(
                &state,
                &mission_id,
                format!("Run identity worker failed: {error}"),
                area.safe_house.clone(),
            )
            .await);
        }
    };
    let run_id = match run_id {
        Ok(run_id) => run_id,
        Err(error) => {
            return Err(start_failure_with_run(
                &state,
                &mission_id,
                error,
                run,
                area.safe_house.clone(),
            )
            .await);
        }
    };
    #[cfg(feature = "cables-mcp")]
    if let Some(endpoint) = &mut cables_mcp
        && endpoint.bind_run(run_id.as_ref()).is_err()
    {
        return Err(start_failure_with_run(
            &state,
            &mission_id,
            "Cable Run binding failed".to_owned(),
            run,
            area.safe_house.clone(),
        )
        .await);
    }

    let (attempt, predecessor) = previous_hold
        .as_ref()
        .map(|hold| (hold.number, hold.id.clone()))
        .or_else(|| {
            earlier
                .as_ref()
                .map(|record| (record.number, record.id.clone()))
        })
        .map_or((1, None), |(attempt, id)| (attempt + 1, Some(id)));
    let history = match (&resumed_from, &predecessor) {
        (Some(provider_id), _) => RunHistory::Resumed {
            provider_id: provider_id.clone(),
        },
        (None, Some(run)) => RunHistory::HandOff { run: run.clone() },
        (None, None) => RunHistory::Fresh,
    };
    let start = RunStart::new(
        state.clock.now() as f64,
        handler_provider.as_str(),
        state.station_id.as_str(),
        history,
        prompt_record,
    )
    .workspace(workspace);
    let mut new_run = NewRun::builder(new_uid(), mission_id.as_str(), state.station_id.as_str())
        .handle(current_handle(&state, mission_id.as_str()))
        .theater(theater_id.as_str())
        .start(start)
        .number(attempt, predecessor)
        .exposure(exposure.exposures())
        .restrictions(restrictions.clone())
        .ran_on(RanOn::new(
            state.config.status().revision,
            roster::RouteRef::new(
                handler_provider.as_str(),
                model.clone(),
                on_route.as_ref().and_then(|on| on.route.reference().pool),
            ),
        ));
    if let Some(run) = &window_run {
        new_run = new_run
            .window(run.window.as_str())
            .comments_through(comments_through)
            .compacted_to(compacted_to);
    }
    if let Some(account) = accounts::held(&state, &mission_id) {
        new_run = new_run.account(account);
    }
    if !ran_loadout.is_empty() {
        new_run = new_run.loadouts(ran_loadout.clone());
    }
    // What a standing order's definition gave the Run; its evidence is read against this.
    if let Some(origin) = state
        .intake
        .read_claimed(mission_id.as_str())
        .ok()
        .flatten()
        .and_then(|brief| brief.data.sleeper)
        && let Some(definition) = origin.definition
    {
        new_run = new_run.input(RunInput::new(definition, origin.sweep));
    }
    if let Some(brief) = brief_claim(&state, &mission_id) {
        new_run = new_run.brief(brief);
    }
    if let Some(operation) = &mission.operation_id {
        new_run = new_run.operation(operation.as_str());
    }
    if let Some(provider) = &run_id {
        new_run = new_run.provider_id(provider.as_str());
    }
    // Read back after the runner reported its terminal, so another Station re-attaches to
    // exactly what runs.
    if let Some(manifest) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.operation(&mission_id))
    {
        new_run = new_run.launch(recovery::launch_of(&manifest, mission.agent_id.as_deref()));
    }
    let previous_restrictions = state
        .intake
        .latest_run(&mission_id)
        .ok()
        .flatten()
        .and_then(|record| record.restrictions);
    let hold = match open_run(&state, new_run.build()) {
        Ok(record) => {
            if let Some(previous) = &previous_restrictions {
                medical::record_exposure_change(
                    &state,
                    (mission.operation_id.as_deref(), &mission_id),
                    &record.id,
                    previous,
                    &restrictions,
                );
            }
            RunHold {
                id: record.id,
                number: record.number,
                fence: record.fence,
            }
        }
        Err(error) => {
            // Another Station may hold the claim or the Run by now: the cause is kept.
            recovery::note_cause(
                &state,
                &mission_id,
                "start-refused",
                None,
                [(
                    TimelineDetailKey::Reason,
                    match &error {
                        RunError::Io(_) => format!(
                            "the Run record could not be written while the harness started \
                             (a Registry error, not a refusal; the start is tried again): {error}"
                        ),
                        _ => format!(
                            "the Registry refused the Run record while the harness started: \
                             {error}"
                        ),
                    },
                )],
            );
            return Err(start_failure_with_run(
                &state,
                &mission_id,
                format!("Run record could not be written to the Registry: {error}"),
                run,
                area.safe_house.clone(),
            )
            .await);
        }
    };
    if let Some(on) = &on_route {
        routes::record_chosen(
            &state,
            mission.operation_id.as_deref(),
            &mission_id,
            agent_id,
            "chosen",
            on,
        );
    }
    let working = {
        let mut missions = state.missions.lock().map_err(|_| internal_error())?;
        (|| {
            missions.set_hold(&mission_id, hold.clone())?;
            let working = missions.transition(&mission_id, MissionState::Working)?;
            // A resumed Run is one the Mission already has.
            let working = match run_id.clone() {
                Some(run_id) if !working.run_ids.contains(&run_id) => {
                    missions.attach_run(&mission_id, run_id)?
                }
                _ => working,
            };
            if let Some(safe_house) = area.safe_house.as_ref().filter(|house| house.is_isolated()) {
                missions.set_safe_house(&mission_id, safe_house.active_report())
            } else {
                Ok(working)
            }
        })()
    };
    let working = match working {
        Ok(working) => working,
        Err(error) => {
            let _ = state.intake.update_run(
                &hold.id,
                &state.station_id,
                hold.fence,
                RunUpdate::default().status(RunStatus::Ended),
            );
            return Err(start_failure_with_run(
                &state,
                &mission_id,
                format!("Mission transition failed: {error:?}"),
                run,
                area.safe_house.clone(),
            )
            .await);
        }
    };
    record_configured_start(&state, &working, "placement", &theater_id, plan.auto_reason);
    #[cfg(feature = "cables-mcp")]
    record_configured_start(&state, &working, "cables", &theater_id, cables_reason);
    let run = Arc::new(Mutex::new(run));
    #[cfg(feature = "publisher")]
    if !raw_input && let Some(telemetry) = &telemetry {
        telemetry.attach_terminal_target(Arc::new(crate::station::acp::MessageInput::new(
            run.clone(),
            typed_interrupt(&state, &mission_id),
        )));
    }
    state.runs.lock().map_err(|_| internal_error())?.insert(
        mission_id.clone(),
        AgentOperation {
            handler_provider: handler_provider.clone(),
            terminal_provider: terminal_provider.clone(),
            working_directory,
            environment,
            model,
            effort,
            cover: cover_audit,
            safe_house: area.safe_house,
            run: run.clone(),
            watchdog,
            exposure,
            gate: RunGate::default(),
            run_id: run_id.clone(),
            clearance: launch_clearance.clone(),
            resumed: false,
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
    );
    #[cfg(feature = "publisher")]
    if let Some(telemetry) = &telemetry {
        if let Some(run_id) = run_id.clone() {
            telemetry.bind(run_id);
        }
        telemetry.publish_lifecycle("working");
    }
    if !ledger_prompt.is_empty() {
        state.ledgers.prompt(
            &state,
            &mission_id,
            run_id.as_ref().map(RunId::as_str),
            &ledger_prompt,
        );
    }
    spawn_event_pump(state.clone(), mission_id, run);
    if let Some(trying) = &mut trying {
        trying.started();
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(StartedMission {
            mission: working,
            handler_provider,
            terminal_provider,
            provider_id: run_id,
        }),
    ))
}
