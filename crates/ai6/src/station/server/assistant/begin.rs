//! Beginning a turn: routing, the reach it is capped to, taking a message and committing it.

use super::*;

impl Desk {
    /// Takes one job and reports whether the harness has the message, or how a commit went.
    /// Nothing the harness says about a message is reported before Universal Exports has
    /// its `accepted`, and nothing at all once Universal Exports refused that `accepted`: it
    /// no longer waits for the job here (it moved to another Station or was given up), so the
    /// harness closes.
    pub(in super::super) async fn handle(self: &Arc<Self>, job: AssistantJob) {
        let message = carries_message(&job);
        if message {
            self.outbox.hold(&job.conversation_id);
        }
        let outcome = self.take(&job).await;
        let accepted = outcome.is_ok();
        let event = match outcome {
            Ok(text) => AssistantEvent::new(AssistantEventKind::Accepted, text),
            Err(reason) => AssistantEvent::new(AssistantEventKind::Rejected, Some(reason)),
        };
        let run_id = self.known_run(&job.conversation_id);
        let route = self.known_route(&job.conversation_id);
        let refused = self
            .outbox
            .answer(
                AssistantReport {
                    route,
                    run: None,
                    station_id: self.state.station_id.clone(),
                    conversation_id: job.conversation_id.clone(),
                    job_id: Some(job.job_id),
                    run_id,
                    events: vec![event],
                },
                message,
            )
            .await;
        if accepted && refused {
            self.close(&job.conversation_id);
        }
    }

    async fn take(self: &Arc<Self>, job: &AssistantJob) -> Result<Option<String>, String> {
        let (bounds, desk) = (self.tables)();
        job.validate(&bounds)?;
        self.check_elevation()?;
        self.check_beside_missions()?;
        self.check_repositories(job)?;
        self.check_skills(job)?;
        if job.close {
            self.close(&job.conversation_id);
            return Ok(None);
        }
        if job.interrupt {
            return self.interrupt(&job.conversation_id).await.map(|()| None);
        }
        if job.commit.is_some() {
            return self.commit(job).await.map(Some);
        }
        if job.cable_confirm.is_some() || job.cable_discard.is_some() {
            return self.decide_cable(job).await.map(|()| None);
        }
        // What this job may run and reach, capped by the Station's roster; a job the roster
        // narrows (a group or person table, or a changed deployment), or under which anything
        // else the harness started with changed, restarts it rather than reach it warm.
        let reach = self.capped_reach(job)?;
        let started = self.started_under(job, &reach);
        let mut lead = Vec::new();
        loop {
            // A message that comes while the turn's message moves to another route follows it.
            self.wait_moved(&job.conversation_id).await;
            let running = self.running(&job.conversation_id);
            if let Some((run, flags, expires, started_under, workspace)) = running {
                if expires > unix_now() + desk.token_margin.0.as_secs_f64()
                    && started_under == started
                {
                    #[cfg(feature = "cables-mcp")]
                    if let Some(cables) = self.cables_of(&job.conversation_id) {
                        cables.update(&job.cables);
                    }
                    // A message that reaches a harness still answering (Universal Exports gave the
                    // answer up) joins the turn in progress, which keeps the note of `personal/` it
                    // started with.
                    let Some(answering) = Self::join_turn(&flags, job)? else {
                        continue;
                    };
                    *flags
                        .last_active
                        .lock()
                        .map_err(|_| "assistant lock failed".to_owned())? = Instant::now();
                    let text = self.message_for(job, &flags.handler).await?;
                    let sent = tokio::task::spawn_blocking(move || {
                        // Noted before the harness can read the message.
                        if let Some(workspace) = &workspace {
                            let mut workspace = workspace
                                .lock()
                                .map_err(|_| "assistant workspace lock failed".to_owned())?;
                            if !answering {
                                workspace.begin_turn();
                            }
                        }
                        Ok::<_, String>(
                            run.read()
                                .map_err(|_| "assistant Run lock failed".to_owned())?
                                .send_message(AgentMessage { text })
                                .map_err(|error| error.to_string()),
                        )
                    })
                    .await
                    .map_err(|error| error.to_string())??;
                    let Err(error) = sent else {
                        return Ok(None);
                    };
                    // A harness that died between turns is found out by the send that fails:
                    // the message goes to a resumed one, and the person is told why.
                    (self.log)(&format!(
                        "assistant conversation {}: the harness is gone ({error}); resuming",
                        conversation_digest(&job.conversation_id)
                    ));
                    lead = vec![format!(
                        "Moneypenny's harness had stopped between messages ({error}); she \
                         resumed it for this one."
                    )];
                    self.close(&job.conversation_id);
                    break;
                }
                // Its token is about to expire, or what it started under changed: the harness
                // starts again.
                self.close(&job.conversation_id);
            }
            break;
        }
        // A harness that has stopped may still be removing the directory the next one uses.
        self.wait_closed(&job.conversation_id, desk.close_wait.0)
            .await;
        if self
            .live
            .lock()
            .map_err(|_| "assistant lock failed")?
            .contains_key(&job.conversation_id)
        {
            return Err("the conversation's previous harness is still closing".to_owned());
        }
        self.outbox.release_closed(&job.conversation_id);
        self.begin(job, Vec::new(), lead, None).await.map(|()| None)
    }

    /// What `handler`'s harness is sent for the job: its message, or, with images, the message
    /// in the content form with the images read from Universal Exports. A handler that takes no
    /// images refuses a job that carries some, saying why; a message whose own text begins as
    /// the form does goes in the form to a handler that reads it, so it is read as text.
    async fn message_for(&self, job: &AssistantJob, handler: &str) -> Result<String, String> {
        let refusal = self.harness.images(handler);
        if job.images.is_empty() {
            return Ok(match (refusal, job.message.starts_with(CONTENT_PREFIX)) {
                (None, true) => MessageContent {
                    text: job.message.clone(),
                    images: Vec::new(),
                }
                .encode(),
                _ => job.message.clone(),
            });
        }
        if let Some(reason) = refusal {
            return Err(format!(
                "the message carries images, and the assistant's harness cannot be shown them: \
                 {reason}"
            ));
        }
        let most = (self.tables)().0.image_bytes.get().unwrap_or(u64::MAX);
        let (exports, conversation, images) = (
            self.exports.clone(),
            job.conversation_id.clone(),
            job.images.clone(),
        );
        let images = tokio::task::spawn_blocking(move || {
            use base64::Engine as _;
            images
                .iter()
                .map(|image| {
                    let bytes = exports.image(&conversation, &image.sha256, most)?;
                    if sha256_hex(&bytes) != image.sha256 {
                        return Err("an image did not arrive as it was sent".to_owned());
                    }
                    Ok(MessageImage {
                        media_type: image.media_type.clone(),
                        data: base64::engine::general_purpose::STANDARD.encode(&bytes),
                    })
                })
                .collect::<Result<Vec<_>, String>>()
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|reason| format!("an image of the message could not be read: {reason}"))?;
        Ok(MessageContent {
            text: job.message.clone(),
            images,
        }
        .encode())
    }

    /// Makes a job's commit in a clone of its own. Answers where it landed.
    async fn commit(&self, job: &AssistantJob) -> Result<String, String> {
        let commit = job.commit.clone().ok_or("the job has no commit")?;
        let houses = self.houses.clone();
        let digest = conversation_digest(&job.conversation_id);
        let limits = workspace::CloneLimits::of(&(self.tables)().1);
        tokio::task::spawn_blocking(move || {
            workspace::commit_once(&houses, &commit, &digest, limits)
        })
        .await
        .map_err(|error| error.to_string())?
    }

    /// Starts or resumes the conversation's harness with the job's message: on the next route with
    /// room when a route's harness does not start (its login gone, say), so one source's trouble
    /// does not stop her. Each route is tried once, none of `failed` at all. `lead` tells the
    /// person why the message is where it is; a `walk` that is stopped starts nothing more.
    pub(super) async fn begin(
        self: &Arc<Self>,
        job: &AssistantJob,
        mut failed: Vec<(RouteRef, String)>,
        lead: Vec<String>,
        walk: Option<&relay::Walk>,
    ) -> Result<(), String> {
        loop {
            if walk.is_some_and(relay::Walk::stopped) {
                return Err("the person stopped the move to another route".to_owned());
            }
            let mut failing = None;
            match self.begin_on(job, &failed, &lead, &mut failing).await {
                Ok(()) => return Ok(()),
                Err(reason) => match failing {
                    Some(route) => {
                        (self.log)(&format!(
                            "assistant conversation {}: route {route} did not start: {reason}",
                            conversation_digest(&job.conversation_id)
                        ));
                        failed.push((route, reason));
                    }
                    None => return Err(reason),
                },
            }
        }
    }

    /// [`Desk::begin`] on one route, none of `failed`. A harness on a route that does not start
    /// names the route in `failing`.
    async fn begin_on(
        self: &Arc<Self>,
        job: &AssistantJob,
        failed: &[(RouteRef, String)],
        lead: &[String],
        failing: &mut Option<RouteRef>,
    ) -> Result<(), String> {
        let state = self.state.current();
        let agent = state
            .roster
            .agent(None, &job.agent_id)
            .map_err(|error| format!("the assistant Agent is not on this roster: {error}"))?;
        // A conversation is of no Operation, so what an Agent may do on one gives it nothing here.
        if let Some(only) = &agent.posted_only_to {
            return Err(format!(
                "Agent {:?} is posted to Operation {only:?} alone and takes no conversation",
                agent.id
            ));
        }
        if medical::is_quarantined(&state, &agent.id, None) {
            return Err(format!("Agent {:?} is quarantined", agent.id));
        }
        let earlier = job
            .route
            .clone()
            .or_else(|| self.known_route(&job.conversation_id));
        let (agent, on, same_route) = self.route_for(&state, agent, earlier.as_ref(), failed)?;
        let handler = agent
            .handler
            .clone()
            .ok_or_else(|| format!("Agent {:?} has no handler", agent.id))?;
        if !self.harness.available(&handler) {
            return Err(format!("this Station has no {handler:?} handler"));
        }
        let handler_settings = agent.handler_settings.clone();
        let message = self.message_for(job, &handler).await?;
        let desk = (self.tables)().1;
        let retry = desk.remove_retry.0;
        // Conversations start at once, so one starting holds its place until it runs.
        let _starting = {
            let live = self.live.lock().map_err(|_| "assistant lock failed")?;
            if !desk
                .live
                .allows(live.len() + self.starting.load(Ordering::Acquire) + 1)
            {
                return Err("this Station runs as many assistant Runs as it may".to_owned());
            }
            self.starting.fetch_add(1, Ordering::AcqRel);
            Starting(&self.starting)
        };
        let area = self.area(&job.conversation_id)?;
        // A harness that cannot keep to the catalog gets none of it, rather than every skill
        // its own configuration finds.
        let no_skills = if job.skills.is_empty() {
            None
        } else {
            self.harness.skills(&handler)
        };
        let installed = match &no_skills {
            Some(reason) => {
                (self.log)(&format!(
                    "assistant conversation {}: skills are unavailable with handler \
                     {handler:?}: {reason}",
                    conversation_digest(&job.conversation_id)
                ));
                Ok(skills::Installed::default())
            }
            None => self.install_skills(job, &area).await,
        };
        let installed = match installed {
            Ok(installed) => installed,
            Err(reason) => {
                remove_area(&area, retry, false);
                return Err(reason);
            }
        };
        let (mut mode, workspace, mut notices) =
            match self.workspace(job, &area, &installed.names).await {
                Ok(prepared) => prepared,
                Err(reason) => {
                    remove_area(&area, retry, false);
                    return Err(reason);
                }
            };
        if self.elevated() {
            notices.push(
                "Risk status: Moneypenny's harness runs with the elevated rights of this Station."
                    .to_owned(),
            );
        }
        if (self.beside_missions)() {
            notices.push(
                "Risk status: Missions on this Station's host can reach Moneypenny's credentials."
                    .to_owned(),
            );
        }
        notices.extend(installed.notices);
        notices.extend(lead.iter().cloned());
        if let (Some(earlier), Some(on), false) = (&earlier, &on, same_route) {
            notices.push(format!(
                "Moneypenny moved from {earlier} to {}: she has this conversation's recap, not \
                 its full history.",
                on.route.reference()
            ));
        }
        if let Some(dir) = installed.dir {
            mode.skills = installed.names;
            mode.skills_dir = Some(dir.to_string_lossy().into_owned());
            mode.skill_commands = state.roster.assistant().skills_allow_tools();
        }
        // A job whose groups cannot be resolved is refused before an account is claimed.
        if let Err(reason) = self.capped_reach(job) {
            remove_area(&area, retry, false);
            return Err(reason);
        }
        // As a Chief of Staff review, the harness keeps only what reaches its model.
        let mut configured = credentials::run_environment(
            &state,
            state.roster.assistant().loadouts(),
            None,
            &agent.env,
        );
        // Her harness starts on the Station's own host.
        credentials::with_own_path(&mut configured);
        let mut environment = vetting::review_environment(&configured);
        // What a route sets is how it reaches its model, whatever its name.
        if let Some(on) = &on {
            environment.extend(on.route.env.values().clone());
        }
        let run_key = run_name(&job.conversation_id);
        // A Run belongs to the source it ran on.
        // A job that names the Run it continues says its native context is on another Station:
        // nothing is resumed here, not even a Run this Station remembers from before.
        let previous = (same_route && job.continues.is_none())
            .then(|| {
                job.run_id
                    .clone()
                    .or_else(|| self.known_run(&job.conversation_id))
            })
            .flatten();
        // Before her own directories below: an account's variables make way for no one else's.
        let site = Site {
            resuming: previous.is_some(),
            on_station: true,
        };
        if let Err(reason) = credentials::issue_for_assistant(
            &state,
            Holder {
                id: &run_key,
                operation: None,
            },
            &agent,
            on.as_ref(),
            site,
            &mut environment,
        ) {
            remove_area(&area, retry, false);
            return Err(reason);
        }
        let mut issued = Issued {
            state: state.clone(),
            run: run_key.clone(),
            running: false,
        };
        // The account is claimed now, so a pool's own network for her applies.
        let reach = match self.capped_reach(job) {
            Ok(reach) => reach,
            Err(reason) => {
                remove_area(&area, retry, false);
                return Err(reason);
            }
        };
        if let Some(pool) = accounts::held(&state, &run_key)
            .and_then(|account| state.station.credentials.catalog()?.pool(&account.pool))
            && let Ok(findings) = state
                .config
                .effective_policy()
                .judge_pool(pool, Some(&state.station_id))
        {
            for finding in findings.found {
                notices.push(format!("Risk status: {}", finding.line()));
            }
        }
        // A harness that cannot be kept to AI6's tools and the reach does not start her, unless
        // the reach is `open`, which asks for nothing to be kept.
        if !reach.network.open()
            && let Some(reason) = self.harness.network(&handler)
        {
            remove_area(&area, retry, false);
            *failing = on.as_ref().map(|on| on.route.reference());
            return Err(format!(
                "Moneypenny does not start on handler {handler:?}: {reason}; an operator who \
                 accepts that sets assistant.network = \"open\" (it reaches everything the Station does)"
            ));
        }
        // An agent whose own settings do not hold it to her tools is reported against the
        // profile the person chose, which may refuse it.
        if let Some(reason) = self.harness.tool_limit(&handler, &handler_settings) {
            let entry = format!("Agent {:?}: {reason}", agent.id);
            match state
                .config
                .effective_policy()
                .judge_assistant_tool_limit(&entry)
            {
                Ok(Some(finding)) => notices.push(format!("Risk status: {}", finding.line())),
                Ok(None) => {}
                Err(refusal) => {
                    remove_area(&area, retry, false);
                    *failing = on.as_ref().map(|on| on.route.reference());
                    return Err(refusal);
                }
            }
        }
        let tools_url = match self.tools_url(&state) {
            Ok(url) => url,
            Err(reason) => {
                remove_area(&area, retry, false);
                return Err(reason);
            }
        };
        // What the harness is given is tried before it starts or resumes, with the address and
        // the token it would get: a chat whose tools cannot be reached is refused, not started
        // with fewer.
        if let Err(reason) = self.check_tools(&tools_url, &job.mcp_token).await {
            remove_area(&area, retry, false);
            return Err(reason);
        }
        environment.insert(ASSISTANT_MCP_URL_ENV.to_owned(), tools_url);
        environment.insert(ASSISTANT_MCP_TOKEN_ENV.to_owned(), job.mcp_token.clone());
        // Her own Claude Code configuration directory, beside the working directory: the
        // Agent's (a shared login's `.credentials.json`, every person's transcripts) stays out
        // of the harness, and each conversation keeps its own. The sandbox denies reading it.
        if let Some(config) = config_dir(Path::new(&area)) {
            if let Err(error) = std::fs::create_dir_all(&config) {
                remove_area(&area, retry, false);
                return Err(format!(
                    "assistant configuration directory not made: {error}"
                ));
            }
            environment.insert(
                "CLAUDE_CONFIG_DIR".to_owned(),
                config.to_string_lossy().into_owned(),
            );
        }
        // Her own temporary directory, so her scripts' `$TMPDIR` is not the per-user one every
        // conversation of the Station's user shares. Claude Code 2.1.310 derives the sandbox's
        // `$TMPDIR` from the harness's own `TMPDIR` (`os.tmpdir()`), and keeps its own temp
        // files under `CLAUDE_CODE_TMPDIR`, so both point here.
        if let Some(temp) = temp_dir(Path::new(&area)) {
            if let Err(error) = std::fs::create_dir_all(&temp) {
                remove_area(&area, retry, false);
                return Err(format!("assistant temporary directory not made: {error}"));
            }
            let temp = temp.to_string_lossy().into_owned();
            environment.insert("TMPDIR".to_owned(), temp.clone());
            environment.insert("CLAUDE_CODE_TMPDIR".to_owned(), temp);
        }
        super::super::session_variables::provide_session(
            &mut environment,
            &super::super::session_variables::Session {
                handler: &handler,
                model: agent.model.as_deref(),
                project_root: Some(&area),
            },
        );
        let flags = Arc::new(Flags {
            busy: AtomicBool::new(true),
            alive: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            interrupting: AtomicBool::new(false),
            last_active: Mutex::new(Instant::now()),
            handler: handler.clone(),
            turn: Mutex::new(Some(job.clone())),
            moving: AtomicBool::new(false),
        });
        #[cfg(feature = "cables-mcp")]
        let cables = match self
            .open_cables(job, &agent.id, &mut mode, &mut environment, &flags)
            .await
        {
            Ok(cables) => cables,
            Err(reason) => {
                remove_area(&area, retry, false);
                return Err(reason);
            }
        };
        let (unavailable, risks) = self.arm(&mut mode, job, &reach, &handler, &environment);
        notices.extend(risks.into_iter().map(|risk| format!("Risk status: {risk}")));
        let mission_id = MissionId::try_new(run_key.clone())
            .map_err(|_| "the conversation cannot name a Run".to_owned())?;
        // A conversation whose account changed takes its Run there; one that cannot starts
        // afresh with the recap.
        let holder = Holder {
            id: &run_key,
            operation: None,
        };
        let moved = match (&previous, accounts::session(&state, &run_key)) {
            (Some(previous), Some(left)) => accounts::follow(
                &state,
                holder,
                &handler,
                &accounts::Left {
                    account: Some(&left.account),
                    history: left.history.as_deref(),
                    working_directory: &area,
                    id: previous,
                },
                &environment,
                accounts::history::Host::Station,
            ),
            _ => Ok(None),
        };
        accounts::note_session(
            &state,
            &run_key,
            accounts::history_directory(&state, &handler, &environment, true),
            on.as_ref().map(|on| on.route.reference()),
        );
        let (previous, not_moved) = match moved {
            Ok(moved) => {
                notices.extend(moved.map(|line| format!("Moneypenny {line}.")));
                (previous, None)
            }
            Err(why) => (None, previous.map(|earlier| Continuation { earlier, why })),
        };
        let mut initial_context: Vec<String> = Some(agent.context.clone())
            .filter(|context| !context.trim().is_empty())
            .into_iter()
            .collect();
        initial_context.extend(job.context.iter().cloned());
        initial_context.extend(unavailable);
        initial_context.extend(no_skills.map(|reason| {
            format!(
                "Skills are unavailable in this conversation ({reason}), so you load none: say \
                 so when the person asks for one."
            )
        }));
        // A resumed harness has the conversation; only one started afresh is given its recap.
        let mut fresh_context = initial_context.clone();
        fresh_context.extend(job.recap.iter().cloned());
        // A harness cannot spend more than its conversation may in all, so that is the cap it is
        // given; the turn's own budget is held by the pump.
        let conversation_budget = self.outbox.limits().conversation_cost_micro_usd.get();
        // Her conversation is one a person is waiting on and writes to again within the hour.
        let (cache_lifetime, _) = super::super::medical::cache_for(
            &state,
            crate::directorates::m::cache::CacheKind::Assistant,
            None,
        );
        let start = AgentStart {
            mission_id: mission_id.clone(),
            agent_id: agent.id.clone(),
            prompt: message.clone(),
            initial_context: fresh_context,
            working_directory: area.clone(),
            clearance: "desk".to_owned(),
            environment: environment.clone(),
            model: agent.model.clone(),
            effort: agent.effort.clone(),
            max_cost_micro_usd: conversation_budget,
            project_settings: false,
            project_mcp: false,
            answer_only: false,
            assistant: Some(mode.clone()),
            overlays: Default::default(),
            loadout: Default::default(),
            web: Default::default(),
            ledger: None,
            cache_lifetime,
        };
        let resume = previous
            .and_then(|previous| RunId::try_new(previous).ok())
            .map(|run_id| AgentResume {
                mission_id,
                run_id,
                message: Some(message.clone()),
                working_directory: area.clone(),
                clearance: "desk".to_owned(),
                environment,
                model: agent.model.clone(),
                effort: agent.effort.clone(),
                max_cost_micro_usd: conversation_budget,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: Some(mode),
                initial_context,
                overlays: Default::default(),
                loadout: Default::default(),
                web: Default::default(),
                cache_lifetime,
            });
        let launched = Launched {
            harness: self.harness.clone(),
            handler: handler.clone(),
            settings: handler_settings.clone(),
            environment: start.environment.clone(),
        };
        let harness = self.harness.clone();
        let conversation = job.conversation_id.clone();
        let elsewhere = job
            .continues
            .clone()
            .map(|earlier| Continuation {
                earlier,
                why: "its native context is on another Station".to_owned(),
            })
            .or(not_moved);
        let started = tokio::task::spawn_blocking(move || {
            let Some(resume) = resume else {
                return harness
                    .start(&handler, &handler_settings, start)
                    .map(|run| (run, None, elsewhere));
            };
            let resumed = resume.run_id.as_str().to_owned();
            match harness.resume(&handler, &handler_settings, resume) {
                // A resumed harness can still fail before it confirms the Run (Claude Code
                // reads the message first): the pump then starts afresh with `start`.
                Ok(run) => Ok((
                    run,
                    Some(Fallback {
                        harness,
                        handler,
                        settings: handler_settings,
                        start,
                        resumed,
                    }),
                    None,
                )),
                // A Run that cannot be resumed (its transcript gone) starts afresh, a new Run
                // that continues the one it could not resume.
                Err(error) => {
                    report_resume_failure(&conversation, &resumed, &error);
                    harness
                        .start(&handler, &handler_settings, start)
                        .map(|run| {
                            let failed = Continuation {
                                earlier: resumed,
                                why: format!("resuming it failed: {error}"),
                            };
                            (run, None, Some(failed))
                        })
                }
            }
        })
        .await
        .map_err(|error| error.to_string())
        .and_then(|started| started);
        let (run, fallback, continued) = match started {
            Ok(started) => started,
            Err(error) => {
                remove_area(&area, retry, false);
                *failing = on.as_ref().map(|on| on.route.reference());
                return Err(format!("the assistant harness did not start: {error}"));
            }
        };
        let run = Arc::new(RwLock::new(run));
        self.live
            .lock()
            .map_err(|_| "assistant lock failed")?
            .insert(
                job.conversation_id.clone(),
                Live {
                    run: run.clone(),
                    token_expires_at: job.token_expires_at,
                    flags: flags.clone(),
                    started: self.started_under(job, &reach),
                    workspace: workspace.clone(),
                    #[cfg(feature = "cables-mcp")]
                    cables,
                },
            );
        let pump = Pump {
            #[cfg(feature = "cables-mcp")]
            left_held: self.left_held.clone(),
            state: state.clone(),
            run_name: run_key,
            agent_id: job.agent_id.clone(),
            route: on.map(|on| on.route.reference()),
            usage: UsageTracker::default(),
            continued: std::cell::RefCell::new(continued),
            unreported_tokens: std::cell::Cell::new(0),
            unreported_cost: std::cell::Cell::new(0),
            turn_cost: 0,
            over_budget: false,
            model: agent.model.clone(),
            conversation_id: job.conversation_id.clone(),
            station_id: state.station_id.clone(),
            run,
            flags,
            area,
            idle: desk.idle,
            remove_retry: retry,
            outbox: self.outbox.clone(),
            live: self.live.clone(),
            known: self.known.clone(),
            stopping: state.stopping.clone(),
            fallback,
            workspace,
            notices,
            exports: self.exports.clone(),
            desk: Arc::downgrade(self),
            runtime: tokio::runtime::Handle::current(),
            tried: failed.to_vec(),
            touched: false,
            moving: None,
            launched,
            tape: super::super::contexts::EventTape::new(
                state.intake.limits().contexts.context_bytes,
            ),
            window_retried: false,
        };
        std::thread::Builder::new()
            .name("ai6-assistant".to_owned())
            .spawn(move || pump.run())
            .map_err(|error| format!("the assistant pump did not start: {error}"))?;
        issued.running = true;
        Ok(())
    }

    /// The route a job of the routed `agent` runs on, and `agent` as it works there; `agent` as it
    /// is for one handler. Whether it stays on `earlier`, the route the conversation last ran on,
    /// and so can resume its Run. A route counts when its handler can be started
    /// here and its source has room.
    ///
    /// # Errors
    ///
    /// Why no route can take the job, naming each: Universal Exports then offers it elsewhere.
    fn route_for(
        &self,
        state: &DaemonState,
        agent: Agent,
        earlier: Option<&RouteRef>,
        failed: &[(RouteRef, String)],
    ) -> Result<(Agent, Option<OnRoute>, bool), String> {
        if !agent.is_routed() {
            return Ok((agent, None, true));
        }
        let harness = self.harness.clone();
        let refuses = move |route: &crate::directorates::m::roster::AgentRoute| {
            let named = route.reference();
            if let Some((_, reason)) = failed.iter().find(|(tried, _)| *tried == named) {
                return Some(reason.clone());
            }
            (!harness.available(&route.handler))
                .then(|| format!("this Station has no {:?} handler", route.handler))
        };
        let private = routes::conversation_privacy(state);
        let place = routes::Place {
            refuses: &refuses,
            clearance: None,
            review: false,
            loadouts: state.roster.assistant().loadouts(),
            private,
        };
        let (on, same) = routes::for_conversation(state, None, &agent, earlier, &place)?;
        let agent = agent.on_route(&on.route);
        Ok((agent, Some(on), same))
    }

    /// What this Station's roster lets `job`'s person run and reach, the deployment capped by
    /// the person's own table and every group table the job names
    /// ([`AssistantSettings::reach_for`]); `Err` when a group table exists but the job carries
    /// no group list to apply it against (the gateway did not resolve the person's groups), so
    /// the Station refuses rather than skip a narrowing and widen. A job with no `person_id`
    /// takes the strictest reach: nothing runs, nothing is reached.
    ///
    /// A pool that sets its own network for Moneypenny ([`AccountPool::assistant_network_policy`])
    /// replaces the roster's network as the base for a run on one of its accounts, the account
    /// the run holds; the person's and groups' tables still narrow it. The job's own network
    /// is then not the gateway's view of the roster's, which would cap the pool's back to it.
    ///
    /// [`AssistantSettings::reach_for`]: crate::directorates::m::assistant::AssistantSettings::reach_for
    /// [`AccountPool::assistant_network_policy`]: crate::directorates::q::pools::AccountPool::assistant_network_policy
    fn capped_reach(&self, job: &AssistantJob) -> Result<AssistantReach, String> {
        let state = self.state.current();
        let mut settings = state.roster.assistant().clone();
        let mut job_reach = job.reach.clone();
        let pool = accounts::held(&state, &run_name(&job.conversation_id))
            .and_then(|account| state.station.credentials.catalog()?.pool(&account.pool));
        if let Some(pool) = pool
            && let Some(policy) = pool.assistant_network_policy()
        {
            settings = settings
                .into_builder()
                .network(policy, pool.assistant_hosts().to_vec())
                .build();
            job_reach.network.policy = policy;
            job_reach.network.allowed_hosts = pool.assistant_hosts().to_vec();
        }
        let job_reach = job_reach.capped_by(&settings.deployment_reach());
        let Some(person) = job.person_id.as_deref() else {
            // No person: the strictest reach, whatever the roster allows anyone.
            return Ok(job_reach.capped_by(&AssistantReach::default()));
        };
        Ok(job_reach.capped_by(&settings.reach_for(person, job_groups(job, &settings)?)))
    }

    /// A digest of what a harness for `job` starts under, past its token's expiry: the tool
    /// token it is handed, `reach`, the repositories of its workspace, its skills with the pin of
    /// the overlay this Station's catalog gives each, and the catalog settings that decide how they
    /// load (`skills_allow_tools`). A running harness started under another
    /// is restarted, so a narrowed or withdrawn permission never outlives its message.
    fn started_under(&self, job: &AssistantJob, reach: &AssistantReach) -> String {
        let state = self.state.current();
        let settings = state.roster.assistant();
        let skills: Vec<_> = job
            .skills
            .iter()
            .map(|name| {
                let pin = skill_ref(name)
                    .and_then(|(overlay, _)| {
                        state
                            .station
                            .credentials
                            .catalog()
                            .and_then(|catalog| {
                                catalog.overlays().get(&coqui_aos::normalize_name(overlay))
                            })
                            .and_then(|record| record.pin())
                    })
                    .map(|pin| pin.to_string());
                (name, pin)
            })
            .collect();
        #[derive(serde::Serialize)]
        struct Under<'a> {
            token: String,
            reach: &'a AssistantReach,
            workspace: Option<(&'a String, &'a BTreeMap<String, String>)>,
            skills: Vec<(&'a String, Option<String>)>,
            skills_allow_tools: bool,
            routes: Option<Vec<String>>,
        }
        let under = Under {
            token: workspace::sha256_hex(job.mcp_token.as_bytes()),
            reach,
            workspace: job
                .workspace
                .as_ref()
                .map(|workspace| (&workspace.personal, &workspace.shared)),
            skills,
            skills_allow_tools: settings.skills_allow_tools(),
            routes: state.roster.agent(None, &job.agent_id).ok().map(|agent| {
                agent
                    .route_list()
                    .iter()
                    .map(|route| route.reference().to_string())
                    .collect()
            }),
        };
        let under = serde_json::to_string(&under).unwrap_or_default();
        workspace::sha256_hex(under.as_bytes())
    }

    /// Gives `mode` what `reach` lets her run and reach: the network policy, and the
    /// interpreters when `handler`'s harness can sandbox them here, or without a sandbox when
    /// `reach.unsandboxed_scripts` allows it (loud: every page she
    /// fetches and every person she serves effectively gets a shell as the Station user).
    /// Answers the line that tells her scripts are unavailable, when they are, which the
    /// Station's log also gets with the reason.
    fn arm(
        &self,
        mode: &mut AssistantMode,
        job: &AssistantJob,
        reach: &AssistantReach,
        handler: &str,
        environment: &BTreeMap<String, String>,
    ) -> (Option<String>, Vec<String>) {
        let digest = conversation_digest(&job.conversation_id);
        let mut risks = Vec::new();
        let reach_policy = reach.network.policy;
        let network_reach = NetworkReach::of(reach_policy, &reach.network.allowed_hosts);
        if network_reach != NetworkReach::None {
            let mut facts = StationFacts::default();
            facts.assistant.network_reach = network_reach;
            if let Ok(findings) = self.state.config.effective_policy().judge_facts(&facts) {
                for finding in findings.found {
                    if finding.key == "assistant.network_reach" {
                        risks.push(finding.line());
                    }
                }
            }
        }
        mode.network = reach.network.clone();
        if reach.interpreters.is_empty() {
            return (None, risks);
        }
        // A shell interpreter runs anything in the sandbox; name it so the operator sees it.
        if let Some(shell) = reach.interpreters.iter().find(|name| is_shell(name)) {
            risks.push(format!(
                "assistant.interpreters includes {shell:?}: a shell can launch any program the sandbox allows"
            ));
        }
        if let Some(reason) = self.harness.scripts(handler, environment) {
            if !reach.unsandboxed_scripts {
                (self.log)(&format!(
                    "warning: assistant conversation {digest}: scripts are unavailable on this Station: \
                     {reason}"
                ));
                return (
                    Some(format!(
                        "Scripts are unavailable on this Station ({reason}), so you have no shell \
                     and run nothing: say so when the person asks for a script."
                    )),
                    risks,
                );
            }
            risks.push(
                "Moneypenny's scripts run unsandboxed and can reach files, credentials and networks available to the Station's user.".to_owned(),
            );
            mode.unsandboxed = true;
        }
        mode.interpreters = reach.interpreters.clone();
        if !mode.files.is_empty() {
            mode.read_only = vec![
                workspace::SHARED.to_owned(),
                "CLAUDE.md".to_owned(),
                "AGENTS.md".to_owned(),
            ];
        }
        (None, risks)
    }
}

#[cfg(test)]
mod tests {

    use std::path::Path;

    use super::super::*;
    use crate::directorates::registry::contexts::{
        ContextSource, EVENTS_FORMAT as CONTEXT_EVENTS_FORMAT,
    };
    use crate::directorates::section_00::assistant::AssistantChange;

    use crate::directorates::section_00::agent::RunNetwork as NetOf;

    /// `message` with [`TEST_IMAGE`].
    fn with_image(conversation: &str, message: &str) -> AssistantJob {
        let mut job = job(conversation, message);
        job.images = vec![crate::AssistantImage {
            sha256: sha256_hex(TEST_IMAGE),
            media_type: "image/png".to_owned(),
            bytes: TEST_IMAGE.len() as u64,
        }];
        job
    }

    #[tokio::test]
    async fn an_image_reaches_a_harness_that_takes_images_with_its_message() {
        let fixture = fixture(true, Duration::from_secs(60));
        *fixture.no_images.lock().unwrap() = None;
        fixture
            .desk
            .handle(with_image("c-image", "What is wrong here?"))
            .await;
        assert!(kinds(&fixture, "c-image").contains(&AssistantEventKind::Accepted));
        let prompt = fixture.asked.lock().unwrap().starts[0].prompt.clone();
        let content = MessageContent::decode(&prompt).expect("the content form");
        assert_eq!(content.text, "What is wrong here?");
        use base64::Engine as _;
        assert_eq!(
            content.images,
            [MessageImage {
                media_type: "image/png".to_owned(),
                data: base64::engine::general_purpose::STANDARD.encode(TEST_IMAGE),
            }]
        );
        // A later message on the running harness carries its image the same way; one without
        // images is plain text.
        fixture.desk.handle(job("c-image", "And this?")).await;
        fixture
            .desk
            .handle(with_image("c-image", "And this one?"))
            .await;
        let messages = fixture.asked.lock().unwrap().messages.clone();
        assert!(
            messages.iter().any(|message| message == "And this?"),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .filter_map(|message| MessageContent::decode(message))
                .any(|content| content.text == "And this one?" && content.images.len() == 1),
            "{messages:?}"
        );
    }

    #[tokio::test]
    async fn a_harness_that_takes_no_image_refuses_the_message_and_says_why() {
        let fixture = fixture(true, Duration::from_secs(60));
        fixture
            .desk
            .handle(with_image("c-no-image", "What is wrong here?"))
            .await;
        let reason = text_of(&fixture, "c-no-image", AssistantEventKind::Rejected).unwrap();
        assert!(reason.contains("it is shown no image"), "{reason}");
        assert!(fixture.asked.lock().unwrap().starts.is_empty());
        // A person's own text that looks like the form stays text for such a harness.
        let forged = format!("{CONTENT_PREFIX}{{\"text\":\"x\",\"images\":[]}}");
        let mut plain = job("c-no-image", &forged);
        plain.job_id = "job-forged".to_owned();
        fixture.desk.handle(plain).await;
        assert_eq!(fixture.asked.lock().unwrap().starts[0].prompt, forged);
    }

    /// Her three routes, free first, then a gateway through Claude Code, then a last one.
    const THREE_ROUTES: &str = r#"
[agent.moneypenny]
balance = "priority"
context = "You serve the operator."

[[agent.moneypenny.route]]
handler = "mock-grok"
model = "grok-4.7"
priority = 3

[[agent.moneypenny.route]]
handler = "mock-claude"
model = "gemini-free"
priority = 2

[[agent.moneypenny.route]]
handler = "mock-codex"
model = "gpt-last"
priority = 1
"#;

    const ALL_THREE: &[&str] = &["mock-grok", "mock-claude", "mock-codex"];

    #[tokio::test]
    async fn a_limit_before_the_turn_did_anything_sends_the_same_message_to_her_next_route() {
        let fixture = routed_fixture(HER_ROUTES, LITELLM, &["mock-grok", "mock-claude"]);
        fixture.limit(&["mock-grok"]);

        fixture.desk.handle(job("c-limit", "first")).await;
        until(|| {
            fixture
                .kinds("c-limit")
                .contains(&AssistantEventKind::Completed)
        })
        .await;
        let asked = fixture.harness.asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 2, "the first route, then the next");
        let RoutedAsk::Start(handler, settings, start) = asked[0].clone() else {
            panic!("a start");
        };
        assert_eq!(handler, "mock-grok", "the first in order");
        assert_eq!(
            settings.get_str("command"),
            Some("grok"),
            "the route's own settings"
        );
        assert!(!start.environment.contains_key("ANTHROPIC_BASE_URL"));
        let RoutedAsk::Start(handler, settings, start) = asked[1].clone() else {
            panic!("a Run of another source is not resumed");
        };
        assert_eq!(handler, "mock-claude");
        assert!(settings.is_empty());
        assert_eq!(start.prompt, "first", "the message that met the limit");
        assert_eq!(start.model.as_deref(), Some("gemini-free"));
        assert_eq!(start.effort.as_deref(), Some("low"));
        assert_eq!(
            start.environment["ANTHROPIC_BASE_URL"], "https://llm.example",
            "the route's env passes what her environment otherwise keeps out"
        );
        assert_eq!(
            start.environment["ANTHROPIC_AUTH_TOKEN"], "fake-litellm-0451",
            "the route's secret"
        );
        assert!(
            start
                .initial_context
                .iter()
                .any(|line| line == "Earlier in this conversation: hello."),
            "afresh, with its recap: {:?}",
            start.initial_context
        );
        let kinds = fixture.kinds("c-limit");
        assert!(
            !kinds.contains(&AssistantEventKind::Limit)
                && !kinds.contains(&AssistantEventKind::Closed),
            "the conversation neither ends nor shows an error: {kinds:?}"
        );
        let told = fixture.texts("c-limit", AssistantEventKind::Notice);
        assert!(
            told.iter()
                .any(|text| text.contains("mock-grok grok-4.7") && text.contains("out of quota")),
            "{told:?}"
        );
        assert!(
            told.iter()
                .any(|text| text.contains("moved from mock-grok grok-4.7 to mock-claude")),
            "the person is told which route took over: {told:?}"
        );
        assert_eq!(
            fixture.last_route("c-limit"),
            Some(RouteRef::new(
                "mock-claude",
                Some("gemini-free".to_owned()),
                None
            )),
            "Universal Exports learns the new route with the new Run"
        );
        let marked = fixture
            .state
            .intake
            .accounts()
            .unwrap()
            .into_iter()
            .find(|row| row.limited_until.is_some())
            .expect("the route is marked for every Station");
        assert!(routes::is_implicit(&marked.account.pool));
        assert!(marked.active.is_empty(), "its claim is freed");
    }

    #[tokio::test]
    async fn she_walks_her_routes_once_each_while_they_report_limits() {
        let fixture = routed_fixture(THREE_ROUTES, LITELLM, ALL_THREE);
        fixture.limit(&["mock-grok", "mock-claude"]);

        fixture.desk.handle(job("c-walk", "first")).await;
        until(|| {
            fixture
                .kinds("c-walk")
                .contains(&AssistantEventKind::Completed)
        })
        .await;
        assert_eq!(
            fixture.started(),
            ["mock-grok", "mock-claude", "mock-codex"]
        );
        assert_eq!(fixture.last_route("c-walk").unwrap().handler, "mock-codex");
        assert!(!fixture.kinds("c-walk").contains(&AssistantEventKind::Limit));
    }

    #[tokio::test]
    async fn with_no_route_left_a_limit_ends_the_turn_with_the_notice_as_before() {
        let fixture = routed_fixture(THREE_ROUTES, LITELLM, ALL_THREE);
        fixture.limit(ALL_THREE);

        fixture.desk.handle(job("c-spent", "first")).await;
        until(|| {
            fixture
                .kinds("c-spent")
                .contains(&AssistantEventKind::Closed)
        })
        .await;
        assert_eq!(
            fixture.started(),
            ["mock-grok", "mock-claude", "mock-codex"],
            "each route once, and no more"
        );
        let kinds = fixture.kinds("c-spent");
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == AssistantEventKind::Limit)
                .count(),
            1,
            "the last limit is shown: {kinds:?}"
        );
        let told = fixture.texts("c-spent", AssistantEventKind::Notice);
        assert!(
            told.iter()
                .any(|text| text.contains("next message takes another route")),
            "{told:?}"
        );
    }

    #[tokio::test]
    async fn a_limit_after_text_or_a_tool_call_is_never_sent_again() {
        for (conversation, shown) in [
            ("c-text", event("text", Some("Here is the beginning"))),
            ("c-tool", {
                let mut call = event("tool", None);
                call.tools = vec!["publish_page".to_owned()];
                call
            }),
        ] {
            let fixture = routed_fixture(HER_ROUTES, LITELLM, &["mock-grok", "mock-claude"]);
            fixture.limit(&["mock-grok"]);
            *fixture.harness.before_limit.lock().unwrap() = Some(shown);

            fixture.desk.handle(job(conversation, "first")).await;
            until(|| {
                fixture
                    .kinds(conversation)
                    .contains(&AssistantEventKind::Closed)
            })
            .await;
            assert_eq!(
                fixture.started(),
                ["mock-grok"],
                "{conversation}: nothing resent"
            );
            let kinds = fixture.kinds(conversation);
            assert!(kinds.contains(&AssistantEventKind::Limit), "{kinds:?}");
            assert!(
                fixture
                    .texts(conversation, AssistantEventKind::Notice)
                    .iter()
                    .any(|text| text.contains("next message takes another route")),
                "{conversation}: the notice, as before"
            );
        }
    }

    #[tokio::test]
    async fn a_stop_during_the_move_ends_the_walk_before_another_route_starts() {
        let fixture = routed_fixture(THREE_ROUTES, LITELLM, ALL_THREE);
        fixture.limit(&["mock-grok"]);
        *fixture.harness.slow.lock().unwrap() = vec!["mock-claude".to_owned()];
        *fixture.harness.logged_out.lock().unwrap() = vec!["mock-claude".to_owned()];

        fixture.desk.handle(job("c-stop", "first")).await;
        until(|| fixture.harness.waiting.load(Ordering::SeqCst) == 1).await;
        fixture.desk.handle(interruption("c-stop", "1")).await;
        fixture.harness.release.store(true, Ordering::SeqCst);
        until(|| {
            fixture
                .kinds("c-stop")
                .contains(&AssistantEventKind::Closed)
        })
        .await;
        let kinds = fixture.kinds("c-stop");
        assert!(
            kinds.contains(&AssistantEventKind::Interrupted),
            "{kinds:?}"
        );
        assert_eq!(
            fixture.started(),
            ["mock-grok"],
            "the route that failed to start did not hand the message to the third"
        );
    }

    #[tokio::test]
    async fn a_stop_that_comes_as_the_new_route_starts_stops_its_answer() {
        let fixture = routed_fixture(HER_ROUTES, LITELLM, &["mock-grok", "mock-claude"]);
        fixture.limit(&["mock-grok"]);
        *fixture.harness.slow.lock().unwrap() = vec!["mock-claude".to_owned()];

        fixture.desk.handle(job("c-late", "first")).await;
        until(|| fixture.harness.waiting.load(Ordering::SeqCst) == 1).await;
        fixture.desk.handle(interruption("c-late", "1")).await;
        fixture.harness.release.store(true, Ordering::SeqCst);
        until(|| {
            fixture
                .kinds("c-late")
                .contains(&AssistantEventKind::Interrupted)
        })
        .await;
        assert_eq!(
            fixture.harness.interrupts.load(Ordering::SeqCst),
            1,
            "the harness that took over was stopped"
        );
        fixture.closed("c-late").await;
    }

    #[tokio::test]
    async fn a_route_whose_harness_does_not_start_gives_way_to_the_next_and_with_none_left_she_is_refused()
     {
        let fixture = routed_fixture(HER_ROUTES, LITELLM, &["mock-grok", "mock-claude"]);
        *fixture.harness.logged_out.lock().unwrap() = vec!["mock-grok".to_owned()];
        fixture.desk.handle(job("c-out", "hello")).await;
        until(|| {
            fixture
                .kinds("c-out")
                .contains(&AssistantEventKind::Completed)
        })
        .await;
        assert_eq!(fixture.last_route("c-out").unwrap().handler, "mock-claude");
        assert!(
            fixture
                .kinds("c-out")
                .contains(&AssistantEventKind::Accepted),
            "the person never sees the first route's trouble"
        );

        *fixture.harness.logged_out.lock().unwrap() =
            vec!["mock-grok".to_owned(), "mock-claude".to_owned()];
        fixture.desk.handle(job("c-out-both", "hello")).await;
        until(|| {
            fixture
                .kinds("c-out-both")
                .contains(&AssistantEventKind::Rejected)
        })
        .await;
        let refused = fixture
            .texts("c-out-both", AssistantEventKind::Rejected)
            .remove(0);
        for expected in [
            "mock-grok grok-4.7",
            "mock-claude gemini-free",
            "Authentication required",
        ] {
            assert!(refused.contains(expected), "{refused}");
        }
        assert!(
            fixture
                .state
                .intake
                .accounts()
                .unwrap()
                .iter()
                .all(|row| row
                    .active
                    .iter()
                    .all(|claim| claim.mission != run_name("c-out-both"))),
            "a harness that did not start holds nothing"
        );
    }

    #[tokio::test]
    async fn her_conversation_resumes_on_the_same_route_with_its_settings() {
        let fixture = routed_fixture(HER_ROUTES, LITELLM, &["mock-grok", "mock-claude"]);
        let resume = AssistantJob {
            run_id: Some("provider-earlier".to_owned()),
            route: Some(RouteRef::new(
                "mock-claude",
                Some("gemini-free".to_owned()),
                None,
            )),
            ..job("c-same", "again")
        };
        fixture.desk.handle(resume).await;
        until(|| {
            fixture
                .kinds("c-same")
                .contains(&AssistantEventKind::Completed)
        })
        .await;
        let asked = fixture.harness.asked.lock().unwrap().clone();
        let RoutedAsk::Resume(handler, settings, resume) = &asked[0] else {
            panic!("the Run it ran resumes, though another route comes first in order");
        };
        assert_eq!(handler, "mock-claude");
        assert!(settings.is_empty(), "this route's, not the first's");
        assert_eq!(resume.run_id.as_str(), "provider-earlier");
        assert_eq!(
            resume.environment["ANTHROPIC_AUTH_TOKEN"],
            "fake-litellm-0451"
        );
        assert!(
            !resume
                .initial_context
                .iter()
                .any(|line| line == "Earlier in this conversation: hello."),
            "a resumed harness has the conversation"
        );
        assert!(
            fixture
                .texts("c-same", AssistantEventKind::Notice)
                .is_empty(),
            "nothing moved"
        );
    }

    #[tokio::test]
    async fn an_agent_posted_to_one_operation_alone_takes_no_conversation() {
        assert!(HER_ROUTES.contains("[agent.moneypenny]\n"));
        let posted = HER_ROUTES.replace(
            "[agent.moneypenny]\n",
            "[agent.moneypenny]\nposted_only_to = \"G\"\n",
        );
        let fixture = routed_fixture(&posted, LITELLM, &["mock-grok", "mock-claude"]);
        fixture.desk.handle(job("c-posted", "hello")).await;
        until(|| {
            fixture
                .kinds("c-posted")
                .contains(&AssistantEventKind::Rejected)
        })
        .await;
        let refused = fixture
            .texts("c-posted", AssistantEventKind::Rejected)
            .remove(0);
        assert!(refused.contains("\"G\" alone"), "{refused}");
        assert!(fixture.harness.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_station_with_no_handler_of_hers_refuses_so_another_station_can_take_her() {
        let fixture = routed_fixture(HER_ROUTES, LITELLM, &[]);
        fixture.desk.handle(job("c-none", "hello")).await;
        until(|| {
            fixture
                .kinds("c-none")
                .contains(&AssistantEventKind::Rejected)
        })
        .await;
        let refused = fixture
            .texts("c-none", AssistantEventKind::Rejected)
            .remove(0);
        for expected in [
            "mock-grok grok-4.7",
            "mock-claude gemini-free",
            "no \"mock-grok\" handler",
        ] {
            assert!(refused.contains(expected), "{refused}");
        }
        assert!(fixture.harness.asked.lock().unwrap().is_empty());

        // One handler here: she runs on it, though it comes second.
        *fixture.harness.handlers.lock().unwrap() = vec!["mock-claude".to_owned()];
        fixture.desk.handle(job("c-second", "hello")).await;
        until(|| {
            fixture
                .kinds("c-second")
                .contains(&AssistantEventKind::Completed)
        })
        .await;
        assert_eq!(
            fixture.last_route("c-second").unwrap().handler,
            "mock-claude"
        );
    }

    #[tokio::test]
    async fn with_every_route_out_of_quota_she_is_refused_naming_each_and_a_claim_is_freed_at_close()
     {
        let agents = r#"
[agent.moneypenny]
balance = "priority"
[[agent.moneypenny.route]]
handler = "mock-grok"
model = "grok-4.7"
pool = "grok-free"
[[agent.moneypenny.route]]
handler = "mock-claude"
model = "gemini-free"
"#;
        let loadouts = r#"
[pool.grok-free]
handler = "mock-grok"
named_only = true
[pool.grok-free.account.free]
kind = "harness-login"
max_concurrent = 1
"#;
        let fixture = routed_fixture(agents, loadouts, &["mock-grok", "mock-claude"]);
        let first = crate::directorates::registry::accounts::AccountRef::new("grok-free", "free");

        // Its one place taken, the next conversation goes to the next route.
        fixture.desk.handle(job("c-one", "hello")).await;
        until(|| {
            fixture
                .kinds("c-one")
                .contains(&AssistantEventKind::Completed)
        })
        .await;
        assert_eq!(fixture.last_route("c-one").unwrap().handler, "mock-grok");
        fixture.desk.handle(job("c-two", "hello")).await;
        until(|| {
            fixture
                .kinds("c-two")
                .contains(&AssistantEventKind::Completed)
        })
        .await;
        assert_eq!(fixture.last_route("c-two").unwrap().handler, "mock-claude");

        fixture.closed("c-one").await;
        let row = |state: &DaemonState| {
            state
                .intake
                .accounts()
                .unwrap()
                .into_iter()
                .find(|row| row.account == first)
                .unwrap()
        };
        assert!(row(&fixture.state).active.is_empty(), "freed at close");
        fixture.desk.handle(job("c-three", "hello")).await;
        until(|| {
            fixture
                .kinds("c-three")
                .contains(&AssistantEventKind::Completed)
        })
        .await;
        assert_eq!(fixture.last_route("c-three").unwrap().handler, "mock-grok");
        fixture.closed("c-two").await;
        fixture.closed("c-three").await;

        fixture
            .state
            .intake
            .limit_account(&first, unix_now() + 3_600.0)
            .unwrap();
        let second = routes::implicit_pool(
            "moneypenny",
            &fixture
                .state
                .roster
                .agent(None, "moneypenny")
                .unwrap()
                .route_list()[1],
        );
        fixture
            .state
            .intake
            .limit_account(
                &crate::directorates::registry::accounts::AccountRef::new(second.id(), "login"),
                unix_now() + 3_600.0,
            )
            .unwrap();
        fixture.desk.handle(job("c-four", "hello")).await;
        until(|| {
            fixture
                .kinds("c-four")
                .contains(&AssistantEventKind::Rejected)
        })
        .await;
        let refused = fixture
            .texts("c-four", AssistantEventKind::Rejected)
            .remove(0);
        assert!(refused.contains("grok-4.7 (pool grok-free)"), "{refused}");
        assert!(
            refused.contains("gemini-free: its limit resets"),
            "{refused}"
        );
    }

    #[tokio::test]
    async fn the_plain_form_draws_a_pool_account_as_a_mission_does() {
        // The gateway's token is an account of a kind a provider defines, which Claude Code takes as `anthropic-api`.
        let agents = "[agent.moneypenny]\nhandler = \"claude\"\n";
        let loadouts = r#"
[pool.gateway]
handler = "claude"
[pool.gateway.account.key]
provider = "test_gateway_accounts"
kind = "test-bearer"
[pool.gateway.account.key.settings]
base_url = "https://gateway.example"
auth_token = { secret = "gateway-key" }
"#;
        let fixture = routed_fixture(agents, loadouts, &["claude"]);
        fixture.desk.handle(job("c-plain", "hello")).await;
        until(|| {
            fixture
                .kinds("c-plain")
                .contains(&AssistantEventKind::Completed)
        })
        .await;
        let RoutedAsk::Start(_, _, start) = fixture.harness.asked.lock().unwrap()[0].clone() else {
            panic!("a start");
        };
        assert_eq!(
            start.environment["ANTHROPIC_AUTH_TOKEN"],
            "fake-gateway-key-0451"
        );
        assert_eq!(
            start.environment["ANTHROPIC_BASE_URL"],
            "https://gateway.example"
        );
        assert_eq!(
            fixture.last_route("c-plain"),
            None,
            "one handler has no route to name"
        );
        let held = fixture.state.intake.accounts().unwrap();
        assert_eq!(held[0].active.len(), 1, "her harness holds it");
        fixture.closed("c-plain").await;
        assert!(
            fixture.state.intake.accounts().unwrap()[0]
                .active
                .is_empty()
        );
    }

    /// The network a pool's account hands the assistant's harness, for a pool whose record is
    /// `pool` (the keys after its handler), as the harness was asked to keep it.
    async fn network_on_pool(pool: &str, unlimited: bool) -> (NetOf, Vec<String>) {
        let agents = "[agent.moneypenny]\nhandler = \"mock-claude\"\n";
        let loadouts = format!(
            "[pool.gateway]\nhandler = \"mock-claude\"\n{pool}\n\
             [pool.gateway.account.key]\nkind = \"claude-oauth-token\"\nsecret = \"gateway-key\"\n"
        );
        let fixture = routed_fixture(agents, &loadouts, &["mock-claude"]);
        if unlimited {
            *fixture.harness.unlimited.lock().unwrap() = vec!["mock-claude".to_owned()];
        }
        let named = AssistantJob {
            person_id: Some("eve".to_owned()),
            ..job("c-net", "hello")
        };
        fixture.desk.handle(named).await;
        until(|| {
            let kinds = fixture.kinds("c-net");
            kinds.contains(&AssistantEventKind::Completed)
                || kinds.contains(&AssistantEventKind::Rejected)
        })
        .await;
        let asked = fixture.harness.asked.lock().unwrap().clone();
        let network = asked
            .iter()
            .find_map(|ask| match ask {
                RoutedAsk::Start(_, _, start) => {
                    start.assistant.as_ref().map(|mode| mode.network.clone())
                }
                RoutedAsk::Resume(..) => None,
            })
            .unwrap_or_else(|| NetOf {
                allowed_hosts: vec!["none started".to_owned()],
                ..NetOf::default()
            });
        let rejected = fixture.texts("c-net", AssistantEventKind::Rejected);
        if !asked.is_empty() {
            fixture.closed("c-net").await;
        }
        (network, rejected)
    }

    #[tokio::test]
    async fn a_pool_limit_applies_to_its_accounts_runs() {
        let (default, _) = network_on_pool("", false).await;
        assert_eq!(
            ai6_diptel::word_of(&default.policy),
            "denied",
            "a pool that sets none leaves the record's"
        );
        let (limited, _) = network_on_pool(
            "assistant_network = \"limited\"\nassistant_allowed_hosts = [\"docs.example.com\"]",
            false,
        )
        .await;
        assert_eq!(ai6_diptel::word_of(&limited.policy), "limited");
        assert_eq!(limited.allowed_hosts, ["docs.example.com"]);
        let (open, _) = network_on_pool("assistant_network = \"open\"", false).await;
        assert_eq!(ai6_diptel::word_of(&open.policy), "open");
    }

    #[tokio::test]
    async fn a_harness_that_cannot_be_limited_does_not_start_her_unless_the_reach_is_open() {
        let (started, rejected) = network_on_pool("", true).await;
        assert_eq!(started.allowed_hosts, ["none started"], "{started:?}");
        assert!(
            rejected
                .iter()
                .any(|text| text.contains("does not start on handler")
                    && text.contains("it has tools of its own")
                    && text.contains("assistant.network")),
            "{rejected:?}"
        );
        let (open, rejected) = network_on_pool("assistant_network = \"open\"", true).await;
        assert_eq!(ai6_diptel::word_of(&open.policy), "open", "{rejected:?}");
    }

    #[tokio::test]
    async fn a_harness_with_no_record_has_its_events_filed_and_said_so() {
        let fixture = fixture(true, IDLE);
        fixture
            .desk
            .handle(job("c-acp", "Which Stations are busy?"))
            .await;
        until(|| kinds(&fixture, "c-acp").contains(&AssistantEventKind::Completed)).await;
        let context = fixture
            .desk
            .state
            .intake
            .run_context("provider-assistant-1")
            .unwrap()
            .expect("filed at the turn's end");
        assert_eq!(context.source, ContextSource::Events);
        assert_eq!(context.format, CONTEXT_EVENTS_FORMAT);
        let kinds: Vec<String> = context
            .content
            .lines()
            .map(|line| {
                serde_json::from_str::<serde_json::Value>(line).unwrap()["kind"].to_string()
            })
            .collect();
        assert!(kinds.contains(&"\"completed\"".to_owned()), "{kinds:?}");
    }

    /// Her conversations take their loadouts from her settings record, as a charge does: the
    /// catalog entry named `moneypenny` reaches nothing of her harness until the setting names it.
    #[tokio::test]
    async fn her_harness_gets_a_loadouts_path_only_when_her_settings_name_it() {
        let fixture = fixture(true, IDLE);
        fixture
            .desk
            .handle(job("c-1", "Which Stations are busy?"))
            .await;
        until(|| kinds(&fixture, "c-1").contains(&AssistantEventKind::Completed)).await;
        let start = fixture.asked.lock().unwrap().starts[0].clone();
        assert_eq!(
            start.environment.get("PATH").cloned(),
            std::env::var("PATH").ok(),
            "the Station's own: the catalog entry named for her codename is not hers unless her \
             settings name it"
        );
    }

    #[tokio::test]
    async fn a_refused_job_starts_no_harness_and_says_why() {
        let mut fixture = fixture(true, IDLE);
        use crate::directorates::m::config::ConfigProvider as _;
        let directory = tempfile::tempdir().unwrap();
        let mut state = crate::station::server::tests::test_state(directory.path(), "", AGENTS);
        std::fs::write(
            directory.path().join("policies.toml"),
            "use = \"attended\"\n",
        )
        .unwrap();
        let provider = crate::directorates::m::config::FileProvider::new(directory.path());
        let snapshot = provider.load("").unwrap();
        state.config = Arc::new(crate::station::server::reload::LiveConfig::new(
            Arc::new(provider),
            "",
            snapshot,
            Arc::new(crate::directorates::m::roster::Roster::read_dir(directory.path()).unwrap()),
            None,
        ));
        fixture.desk_mut().state = state;
        fixture.desk_mut().beside_missions = Arc::new(|| true);
        fixture.desk.handle(job("c-beside", "hello")).await;
        let rejected = fixture
            .reports
            .lock()
            .unwrap()
            .iter()
            .flat_map(|report| report.events.iter())
            .find(|event| event.kind == AssistantEventKind::Rejected)
            .and_then(|event| event.text.clone())
            .expect("the person is told");
        assert!(rejected.contains("read her tokens"), "{rejected}");
        assert!(fixture.asked.lock().unwrap().starts.is_empty());
    }

    #[tokio::test]
    async fn an_idle_harness_closes_and_the_next_message_resumes_its_provider_id() {
        let fixture = fixture(true, Duration::from_millis(50));
        fixture.desk.handle(job("c-2", "first")).await;
        until(|| kinds(&fixture, "c-2").contains(&AssistantEventKind::Closed)).await;
        assert!(fixture.desk.live.lock().unwrap().is_empty());
        fixture.desk.handle(job("c-2", "second")).await;
        until(|| {
            kinds(&fixture, "c-2")
                .iter()
                .filter(|kind| **kind == AssistantEventKind::Completed)
                .count()
                == 2
        })
        .await;
        let asked = fixture.asked.lock().unwrap();
        assert_eq!(asked.starts.len(), 1);
        assert_eq!(asked.resumes.len(), 1);
        let resume = &asked.resumes[0];
        assert_eq!(resume.run_id.as_str(), "provider-assistant-1");
        assert_eq!(resume.message.as_deref(), Some("second"));
        assert_eq!(resume.assistant, Some(AssistantMode::moneypenny()));
        assert_eq!(
            resume.working_directory, asked.starts[0].working_directory,
            "Claude Code resumes a Run only from the directory that recorded it"
        );
        assert_eq!(
            resume.initial_context,
            ["You serve the operator.", "You are Moneypenny."],
            "the instructions come again, never the recap of a conversation it has"
        );
        assert!(Path::new(&resume.working_directory).is_dir());
    }

    #[tokio::test]
    async fn an_idle_close_keeps_the_configuration_directory_a_resume_reads() {
        let fixture = fixture(true, Duration::from_millis(50));
        fixture.desk.handle(job("c-k", "first")).await;
        until(|| kinds(&fixture, "c-k").contains(&AssistantEventKind::Closed)).await;
        let start = fixture.asked.lock().unwrap().starts[0].clone();
        let config = PathBuf::from(&start.environment["CLAUDE_CONFIG_DIR"]);
        assert!(config.is_dir(), "the transcript a resume reads is kept");
        assert!(
            !Path::new(&start.working_directory).exists(),
            "the rest goes"
        );
        fixture.desk.handle(job("c-k", "second")).await;
        until(|| fixture.asked.lock().unwrap().resumes.len() == 1).await;
        let asked = fixture.asked.lock().unwrap();
        assert_eq!(
            asked.resumes[0].environment["CLAUDE_CONFIG_DIR"],
            start.environment["CLAUDE_CONFIG_DIR"]
        );
    }

    #[tokio::test]
    async fn a_turn_the_agent_cancels_ends_and_the_next_message_reaches_it_warm() {
        let fixture = scripted(true, IDLE, Script::CancelsTurn, Script::CancelsTurn);
        fixture.desk.handle(job("c-1", "Run this")).await;
        until(|| kinds(&fixture, "c-1").contains(&AssistantEventKind::Completed)).await;
        assert_eq!(
            kinds(&fixture, "c-1"),
            [
                AssistantEventKind::Accepted,
                AssistantEventKind::Notice,
                AssistantEventKind::Completed
            ]
        );
        fixture.desk.handle(job("c-1", "And now?")).await;
        assert_eq!(fixture.asked.lock().unwrap().messages, ["And now?"]);
        assert_eq!(fixture.asked.lock().unwrap().starts.len(), 1);
    }

    #[tokio::test]
    async fn a_refused_tool_is_told_to_the_person_since_the_answer_may_be_empty() {
        let fixture = scripted(true, IDLE, Script::Refused, Script::Refused);
        fixture.desk.handle(job("c-1", "Read that")).await;
        until(|| kinds(&fixture, "c-1").contains(&AssistantEventKind::Completed)).await;
        assert_eq!(
            kinds(&fixture, "c-1"),
            [
                AssistantEventKind::Accepted,
                AssistantEventKind::Notice,
                AssistantEventKind::Completed
            ]
        );
        let reports = fixture.reports.lock().unwrap();
        let notice = reports
            .iter()
            .flat_map(|report| report.events.iter())
            .find(|event| event.kind == AssistantEventKind::Notice)
            .and_then(|event| event.text.clone())
            .unwrap();
        assert!(notice.contains("refused read_file"), "{notice}");
    }

    #[tokio::test]
    async fn a_message_reaches_a_harness_whose_output_is_being_waited_on() {
        let fixture = scripted(true, IDLE, Script::ReadsLong, Script::ReadsLong);
        fixture.desk.handle(job("c-1", "First")).await;
        let completed = |want: usize| {
            kinds(&fixture, "c-1")
                .iter()
                .filter(|kind| **kind == AssistantEventKind::Completed)
                .count()
                == want
        };
        until(|| completed(1)).await;
        fixture.desk.handle(job("c-1", "Second")).await;
        until(|| completed(2)).await;
        assert!(
            !fixture.asked.lock().unwrap().read_ran_out,
            "the message waited for the read to give up"
        );
    }

    /// The `continued` events the Station reported for `conversation`: the earlier Run each
    /// names and the reason it gives.
    fn continuations(fixture: &Fixture, conversation: &str) -> Vec<(Option<String>, String)> {
        fixture
            .reports
            .lock()
            .unwrap()
            .iter()
            .filter(|report| report.conversation_id == conversation)
            .flat_map(|report| report.events.iter())
            .filter(|event| event.kind == AssistantEventKind::Continued)
            .map(|event| {
                (
                    event.continues.clone(),
                    event.text.clone().unwrap_or_default(),
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn a_failed_resume_keeps_the_previous_run_id() {
        let fixture = fixture(false, IDLE);
        let mut resumed = job("c-kept", "hello again");
        resumed.run_id = Some("gone".to_owned());
        fixture.desk.handle(resumed).await;
        until(|| kinds(&fixture, "c-kept").contains(&AssistantEventKind::Completed)).await;
        let continued = continuations(&fixture, "c-kept");
        assert_eq!(continued.len(), 1, "the failed resume is its own entry");
        assert_eq!(continued[0].0.as_deref(), Some("gone"));
        assert!(
            continued[0].1.contains("resuming it failed"),
            "{continued:?}"
        );
        let reports = fixture.reports.lock().unwrap();
        assert!(
            reports
                .iter()
                .filter(|report| report.conversation_id == "c-kept")
                .all(|report| report.run_id.as_deref() != Some("gone")),
            "the new Run is reported under its own ID"
        );
        let order: Vec<&AssistantEventKind> = reports
            .iter()
            .filter(|report| report.conversation_id == "c-kept")
            .flat_map(|report| report.events.iter().map(|event| &event.kind))
            .collect();
        let said = order
            .iter()
            .position(|kind| **kind == AssistantEventKind::Continued)
            .unwrap();
        let answered = order
            .iter()
            .position(|kind| **kind == AssistantEventKind::Completed)
            .unwrap();
        assert!(said < answered, "{order:?}");
    }

    #[tokio::test]
    async fn a_job_that_continues_a_run_resumes_none_and_names_it() {
        let fixture = fixture(true, IDLE);
        let mut elsewhere = job("c-moved", "hello again");
        elsewhere.continues = Some("provider-earlier".to_owned());
        fixture.desk.handle(elsewhere).await;
        until(|| kinds(&fixture, "c-moved").contains(&AssistantEventKind::Completed)).await;
        {
            let asked = fixture.asked.lock().unwrap();
            assert_eq!(asked.starts.len(), 1);
            assert!(asked.resumes.is_empty(), "its context is not here");
        }
        let continued = continuations(&fixture, "c-moved");
        assert_eq!(continued.len(), 1);
        assert_eq!(continued[0].0.as_deref(), Some("provider-earlier"));
        assert!(continued[0].1.contains("another Station"), "{continued:?}");
    }

    #[tokio::test]
    async fn a_turn_whose_accepted_is_refused_reports_nothing_and_its_harness_closes() {
        let mut fixture = fixture(true, IDLE);
        let answers = slow_gateway(&mut fixture, 2, true);
        fixture.desk.handle(job("c-moved", "hello")).await;
        until(|| fixture.desk.live.lock().unwrap().is_empty()).await;
        until(|| fixture.desk.outbox.held.lock().unwrap().is_empty()).await;
        assert_eq!(
            kinds(&fixture, "c-moved"),
            [AssistantEventKind::Accepted],
            "neither the turn nor the harness's closing"
        );
        assert_eq!(answers.lock().unwrap()[0].1, 2, "the turn was held back");
        assert_eq!(fixture.asked.lock().unwrap().starts.len(), 1);
    }

    #[tokio::test]
    async fn a_busy_harness_that_writes_nothing_is_closed_and_the_conversation_told() {
        let fixture = scripted(
            true,
            Duration::from_millis(50),
            Script::Hangs,
            Script::Answers,
        );
        fixture.desk.handle(job("c-hung", "hello")).await;
        until(|| kinds(&fixture, "c-hung").contains(&AssistantEventKind::Closed)).await;
        failed_then_closed(&fixture, "c-hung");
        let reason = text_of(&fixture, "c-hung", AssistantEventKind::Failed).unwrap();
        assert!(reason.contains("wrote nothing"), "{reason}");
        assert!(fixture.desk.live.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_turn_past_its_budget_is_stopped_and_the_person_told_what_it_spent() {
        let mut fixture = scripted(true, IDLE, Script::Costly, Script::Costly);
        Arc::get_mut(&mut fixture.desk)
            .expect("the desk is not shared yet")
            .cap_turn_cost(5_000_000);
        fixture
            .desk
            .handle(job("c-cost", "Summarize every board."))
            .await;
        until(|| kinds(&fixture, "c-cost").contains(&AssistantEventKind::Interrupted)).await;
        let notice = text_of(&fixture, "c-cost", AssistantEventKind::Notice).unwrap();
        assert!(notice.contains("$6.00 of $5.00"), "{notice}");
        assert_eq!(fixture.asked.lock().unwrap().interrupts, 1);
        let reported: u64 = fixture
            .reports
            .lock()
            .unwrap()
            .iter()
            .filter_map(|report| report.run.as_ref()?.cost_micro_usd)
            .sum();
        assert_eq!(
            reported, 6_000_000,
            "its cost reaches the usage a person sees"
        );
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_cable_cancelled_after_her_harness_closed_is_gone_and_so_is_its_endpoint() {
        use crate::directorates::section_00::assistant::AssistantCableDecision;

        let fixture = cable_fixture(Duration::from_millis(100));
        let confirm = hold_a_cable(&fixture, "c-gone", "k-gone").await;
        until(|| kinds(&fixture, "c-gone").contains(&AssistantEventKind::Closed)).await;
        until(|| !fixture.desk.left_held.lock().unwrap().is_empty()).await;
        let decision: &AssistantCableDecision = confirm.cable_confirm.as_ref().unwrap();
        let mut cancel = job("c-gone", "unused");
        cancel.job_id = "cancel-k-gone".to_owned();
        cancel.message = String::new();
        cancel.cable_discard = Some(decision.clone());
        fixture.desk.handle(cancel).await;
        assert!(
            fixture.desk.left_held.lock().unwrap().is_empty(),
            "nothing is kept for a conversation with nothing left to decide"
        );
        fixture.desk.handle(confirm).await;
        let answer = job_answer(&fixture, "confirm-k-gone").unwrap();
        assert_eq!(answer.0, AssistantEventKind::Rejected);
        assert!(answer.1.unwrap().contains("nothing was sent"));
        assert!(!kinds(&fixture, "c-gone").contains(&AssistantEventKind::CableSent));
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_person_confirms_a_cable_after_her_idle_harness_has_closed() {
        let fixture = cable_fixture(Duration::from_millis(100));
        let confirm = hold_a_cable(&fixture, "c-idle", "k-idle").await;
        until(|| kinds(&fixture, "c-idle").contains(&AssistantEventKind::Closed)).await;
        assert!(
            fixture.desk.live.lock().unwrap().is_empty(),
            "no harness runs"
        );

        fixture.desk.handle(confirm.clone()).await;
        let answer = job_answer(&fixture, "confirm-k-idle").unwrap();
        assert_eq!(answer.0, AssistantEventKind::Accepted, "{answer:?}");
        assert!(kinds(&fixture, "c-idle").contains(&AssistantEventKind::CableSent));
        assert_eq!(
            fixture
                .desk
                .state
                .intake
                .audit_records()
                .unwrap()
                .iter()
                .filter(|record| record.action == "cable.send" && record.actor == "person-007")
                .count(),
            1
        );

        // It went once, and the same holds with nothing left held.
        let mut again = confirm;
        again.job_id = "confirm-again".to_owned();
        fixture.desk.handle(again).await;
        let answer = job_answer(&fixture, "confirm-again").unwrap();
        assert_eq!(answer.0, AssistantEventKind::Rejected);
        assert!(
            answer.1.unwrap().contains("sent, dropped or expired"),
            "the person is told plainly"
        );
    }

    #[tokio::test]
    async fn the_station_takes_only_repositories_its_own_roster_gives() {
        let people = tempfile::tempdir().unwrap();
        let fixture = git_fixture(people.path(), Script::Answers);
        let elsewhere = tempfile::tempdir().unwrap();
        let theirs = elsewhere.path().join("eve.git");
        let mine = people.path().join("eve.git");
        let reason = |conversation: &str| {
            events(&fixture, conversation)
                .first()
                .filter(|event| event.kind == AssistantEventKind::Rejected)
                .and_then(|event| event.text.clone())
                .unwrap_or_default()
        };

        // Another repository, or another person's, for this person.
        fixture
            .desk
            .handle(working("c-1", "hi", workspace(&theirs)))
            .await;
        assert!(reason("c-1").contains("roster"), "{}", reason("c-1"));
        let mut other = working("c-2", "hi", workspace(&people.path().join("mallory.git")));
        other.person_id = Some("eve".to_owned());
        fixture.desk.handle(other).await;
        assert!(reason("c-2").contains("roster"), "{}", reason("c-2"));
        // A shared repository under a name the roster gives another.
        let mut wanted = workspace(&mine);
        wanted.shared.insert(
            "ops".to_owned(),
            elsewhere.path().join("ops").to_string_lossy().into_owned(),
        );
        fixture.desk.handle(working("c-3", "hi", wanted)).await;
        assert!(
            reason("c-3").contains("shared repository"),
            "{}",
            reason("c-3")
        );
        // Commits to repositories the roster does not give.
        let shared = AssistantChange::new(BTreeMap::from([(
            "handbook.md".to_owned(),
            Some("x".to_owned()),
        )]));
        fixture
            .desk
            .handle(committing("c-5", &theirs, shared))
            .await;
        assert!(reason("c-5").contains("commit"), "{}", reason("c-5"));
        // The roster's own repository of a group, for a person the job does not put in it.
        let ops = people.path().join("ops");
        let mut outsider = workspace(&mine);
        outsider
            .shared
            .insert("ops".to_owned(), ops.to_string_lossy().into_owned());
        let mut not_member = working("c-7", "hi", outsider);
        not_member.groups = Some(vec!["gone".to_owned()]);
        fixture.desk.handle(not_member).await;
        assert!(
            reason("c-7").contains("shared repository"),
            "{}",
            reason("c-7")
        );
        let edit = AssistantChange::new(BTreeMap::from([(
            "handbook.md".to_owned(),
            Some("y".to_owned()),
        )]));
        let mut not_member = committing("c-8", &ops, edit.clone());
        not_member.groups = None;
        fixture.desk.handle(not_member).await;
        assert!(reason("c-8").contains("commit"), "{}", reason("c-8"));
        // One group's repository under another's name.
        let mut renamed = committing("c-9", &ops, edit);
        renamed.groups = Some(vec!["ops".to_owned(), "gone".to_owned()]);
        if let Some(commit) = renamed.commit.as_mut() {
            commit.group = "gone".to_owned();
        }
        fixture.desk.handle(renamed).await;
        assert!(reason("c-9").contains("commit"), "{}", reason("c-9"));
        assert!(fixture.asked.lock().unwrap().starts.is_empty());
        assert!(!theirs.exists(), "nothing was made where it was told to");

        // The person's own, as the roster fills it in, is taken.
        fixture
            .desk
            .handle(working("c-6", "hi", workspace(&mine)))
            .await;
        until(|| kinds(&fixture, "c-6").contains(&AssistantEventKind::Completed)).await;
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn a_job_without_a_person_takes_the_strictest_reach() {
        let people = tempfile::tempdir().unwrap();
        let agents = station_agents_with(
            people.path(),
            "interpreters = ['python3']\nnetwork = 'open'\n",
        );
        let fixture = on_station(
            &agents,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        // The job asks for everything but names no person.
        let anonymous = AssistantJob {
            person_id: None,
            reach: crate::directorates::section_00::assistant::AssistantReach {
                interpreters: vec!["python3".to_owned()],
                network: crate::directorates::section_00::agent::RunNetwork {
                    policy: crate::NetworkPolicy::Open,
                    allowed_hosts: Vec::new(),
                    ..Default::default()
                },
                unsandboxed_scripts: false,
            },
            ..job("c-a", "Hello.")
        };
        fixture.desk.handle(anonymous).await;
        until(|| kinds(&fixture, "c-a").contains(&AssistantEventKind::Completed)).await;
        let mode = fixture.asked.lock().unwrap().starts[0]
            .assistant
            .clone()
            .unwrap();
        assert!(mode.interpreters.is_empty(), "no person, no scripts");
        assert!(mode.network.reaches_nothing(), "no person, no network");
    }

    /// A conversation whose account reached its limit goes on with its history on another account
    /// of its pool.
    #[tokio::test]
    async fn her_next_turn_is_on_another_account_with_the_conversations_history() {
        use crate::directorates::registry::accounts::AccountRef;

        let account = |name: &str, priority: u8| {
            format!(
                "[pool.desk.account.{name}]\nkind = \"claude-oauth-token\"\n\
                 secret = \"desk-{name}\"\npriority = {priority}\n"
            )
        };
        let loadouts = format!(
            "[pool.desk]\nhandler = \"claude\"\nbalance = \"priority\"\n{}{}",
            account("a", 2),
            account("b", 1)
        );
        let agents =
            "[agent.moneypenny]\nhandler = \"claude\"\ncontext = \"You serve the operator.\"\n";
        let fixture = routed_fixture(agents, &loadouts, &["claude"]);
        let answered = |count: usize| {
            let kinds = fixture.kinds("c-move");
            let done = |kind: &&AssistantEventKind| **kind == AssistantEventKind::Completed;
            kinds.iter().filter(done).count() == count
        };

        fixture.desk.handle(job("c-move", "first")).await;
        until(|| answered(1)).await;
        let RoutedAsk::Start(_, _, start) = fixture.harness.asked.lock().unwrap()[0].clone() else {
            panic!("a start");
        };
        assert_eq!(
            start.environment["CLAUDE_CODE_OAUTH_TOKEN"],
            "fake-desk-a-0451"
        );
        let until_reset = unix_now() + 3_600.0;
        fixture
            .state
            .intake
            .limit_account(&AccountRef::new("desk", "a"), until_reset)
            .unwrap();
        fixture.closed("c-move").await;

        let mut next = job("c-move", "second");
        next.run_id = Some("provider-claude-0".to_owned());
        fixture.desk.handle(next).await;
        until(|| answered(2)).await;
        let RoutedAsk::Resume(_, _, resume) = fixture.harness.asked.lock().unwrap()[1].clone()
        else {
            panic!("the same session, resumed");
        };
        assert_eq!(resume.run_id.as_str(), "provider-claude-0");
        assert_eq!(
            resume.environment["CLAUDE_CODE_OAUTH_TOKEN"],
            "fake-desk-b-0451"
        );
        assert_eq!(
            resume.environment["CLAUDE_CONFIG_DIR"], start.environment["CLAUDE_CONFIG_DIR"],
            "her own directory holds the history"
        );
        let told = fixture.texts("c-move", AssistantEventKind::Notice);
        assert!(
            told.iter()
                .any(|line| line.contains("moved from account desk/a to desk/b")),
            "{told:?}"
        );
    }
}
