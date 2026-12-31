//! The pump that carries a turn's events to the person, and how it stops, shortens or starts afresh.

use super::*;

/// A harness being started, counted against `[assistant.desk] live` until it is dropped.
pub(super) struct Starting<'a>(pub(super) &'a AtomicUsize);

impl Drop for Starting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Reads one harness's events until it ends, idles out or is closed.
pub(super) struct Pump {
    #[cfg(feature = "cables-mcp")]
    pub(super) left_held: LeftHeld,
    pub(super) state: DaemonState,
    /// What its account claim and leases go under.
    pub(super) run_name: String,
    /// The Agent she is, to tell whether her route's pool has another account.
    pub(super) agent_id: String,
    /// The route it runs on, when its Agent has routes.
    pub(super) route: Option<RouteRef>,
    /// What the running harness has reported so far.
    pub(super) usage: UsageTracker,
    /// The earlier Run this harness's Run continues, until the next report tells Universal
    /// Exports.
    pub(super) continued: std::cell::RefCell<Option<Continuation>>,
    /// Tokens reported since the last report to Universal Exports.
    pub(super) unreported_tokens: std::cell::Cell<u64>,
    /// Millionths of a dollar reported since the last report to Universal Exports.
    pub(super) unreported_cost: std::cell::Cell<u64>,
    /// Millionths of a dollar the turn under way has spent, retries included.
    pub(super) turn_cost: u64,
    /// The turn under way was stopped at its budget.
    pub(super) over_budget: bool,
    /// The model the harness runs, as its route or Agent names it.
    pub(super) model: Option<String>,
    pub(super) conversation_id: String,
    pub(super) station_id: String,
    pub(super) run: SharedRun,
    pub(super) flags: Arc<Flags>,
    pub(super) area: String,
    /// How long it may wait for a message, or write nothing while answering.
    pub(super) idle: TimeLimit,
    /// How long removing its directory is tried again.
    pub(super) remove_retry: Duration,
    pub(super) outbox: Outbox,
    pub(super) live: Arc<Mutex<BTreeMap<String, Live>>>,
    pub(super) known: Known,
    pub(super) stopping: Arc<AtomicBool>,
    /// For a resumed harness, how to start afresh should it fail before confirming the
    /// Run.
    pub(super) fallback: Option<Fallback>,
    /// The conversation's workspace, whose turn ends with each `completed` and at close.
    pub(super) workspace: Option<SharedWorkspace>,
    /// What preparing the workspace left to tell, sent with the first event.
    pub(super) notices: Vec<String>,
    /// Where the pages she publishes are uploaded.
    pub(super) exports: Arc<dyn Exports>,
    /// The desk, for a limit that moves the turn's message to another route.
    pub(super) desk: std::sync::Weak<Desk>,
    pub(super) runtime: tokio::runtime::Handle,
    /// The routes already refused or limited for the message that started this harness.
    pub(super) tried: Vec<(RouteRef, String)>,
    /// The turn under way has shown the person text or called a tool.
    pub(super) touched: bool,
    /// Set when a limit sends the turn's message to another route.
    pub(super) moving: Option<relay::Step>,
    /// How the harness was launched, for its handler to say where it keeps the Run.
    pub(super) launched: Launched,
    /// The events it reported, the context of a harness that keeps no record of its own.
    pub(super) tape: super::super::contexts::EventTape,
    /// The conversation's full window was already shortened in this harness for the message that
    /// filled it, so a second time goes to a fresh harness.
    pub(super) window_retried: bool,
}

/// The handler, its settings and the environment a conversation's harness started with.
pub(super) struct Launched {
    pub(super) harness: Arc<dyn Harness>,
    pub(super) handler: String,
    pub(super) settings: HandlerSettings,
    pub(super) environment: BTreeMap<String, String>,
}

/// A fresh start for a conversation whose harness was resumed.
pub(super) struct Fallback {
    pub(super) harness: Arc<dyn Harness>,
    pub(super) handler: String,
    pub(super) settings: HandlerSettings,
    pub(super) start: AgentStart,
    /// The Run the harness was asked to resume.
    pub(super) resumed: String,
}

/// A Run that was not resumed and the new Run that carries its conversation on.
pub(super) struct Continuation {
    /// The Run that stays as it was.
    pub(super) earlier: String,
    /// Why it was not resumed, in AI6's words.
    pub(super) why: String,
}

impl Pump {
    pub(super) fn run(mut self) {
        let mut run_id = None;
        let mut heard = Instant::now();
        let reason = loop {
            if self.flags.stop.load(Ordering::Acquire) {
                break None;
            }
            if self.stopping.load(Ordering::Acquire) {
                break Some("the Station is stopping".to_owned());
            }
            let read = match self.run.read() {
                Ok(run) => {
                    let reported = if run_id.is_none() {
                        checked_run_id(run.session_id().ok().flatten())
                    } else {
                        Ok(None)
                    };
                    match reported {
                        Ok(reported) => {
                            if let Some(id) = reported {
                                self.remember(id.as_str());
                                run_id = Some(id);
                            }
                            run.next_event(crate::station::server::READ_SLICE_MS)
                        }
                        // A Run whose ID cannot be recorded could not be resumed: it fails.
                        Err(why) => Ok(Some(AgentEvent::new("failed", Some(why)))),
                    }
                }
                Err(_) => break Some("assistant Run lock failed".to_owned()),
            };
            // A resumed harness that fails before confirming its Run never had it.
            let failure = match &read {
                Ok(Some(event)) if event.kind == "failed" => {
                    Some(event.text.clone().unwrap_or_default())
                }
                Err(error) => Some(error.to_string()),
                _ => None,
            };
            if let Some(failure) = failure
                && run_id.is_none()
                && let Some(fallback) = self.fallback.take()
            {
                match self.start_afresh(fallback, &failure) {
                    Ok(()) => {
                        heard = Instant::now();
                        continue;
                    }
                    Err(error) => {
                        self.send(
                            None,
                            vec![AssistantEvent::new(AssistantEventKind::Failed, Some(error))],
                        );
                        break Some("the harness failed".to_owned());
                    }
                }
            }
            // A conversation that filled its model's context window starts over, from the recap
            // and the message, once; a harness that was started afresh has nothing more to drop.
            let window_full =
                matches!(&read, Ok(Some(event)) if super::super::fills_the_window(event));
            // The harness shortens its own conversation first, and takes the message again.
            if window_full
                && !self.window_retried
                && let Some(notice) = self.shorten_for_window()
            {
                self.window_retried = true;
                heard = Instant::now();
                self.send(
                    run_id.as_ref(),
                    vec![AssistantEvent::new(
                        AssistantEventKind::Notice,
                        Some(notice),
                    )],
                );
                continue;
            }
            if window_full && let Some(fallback) = self.fallback.take() {
                match self.start_afresh(
                    fallback,
                    "its conversation filled its model's context window",
                ) {
                    Ok(()) => {
                        heard = Instant::now();
                        run_id = None;
                        continue;
                    }
                    Err(error) => {
                        self.send(
                            None,
                            vec![AssistantEvent::new(AssistantEventKind::Failed, Some(error))],
                        );
                        break Some("the harness failed".to_owned());
                    }
                }
            }
            let read = read.map(|event| {
                event.map(|event| {
                    if super::super::fills_the_window(&event) {
                        super::super::failed_for_the_window(event)
                    } else {
                        event
                    }
                })
            });
            match read {
                Ok(Some(event)) => {
                    heard = Instant::now();
                    self.tape.record(&event);
                    let limited = self.count(&event);
                    self.touched |= shows_the_person(&event);
                    let prepared = self.notices.len();
                    let mut shared = Vec::new();
                    if !event.tools.is_empty() {
                        shared = self.shared_bases(&event);
                        self.publish_pages(&event);
                    }
                    let ended = matches!(event.kind.as_str(), "failed" | LIMIT_EVENT);
                    // An agent that ends a turn itself sends no `completed`, and the person
                    // would wait for one until the harness is closed for silence.
                    let cancelled = event.kind == CANCELLED_EVENT
                        || (event.kind == "blocked"
                            && event.text.as_deref() == Some(TURN_CANCELLED));
                    let mut stopped = false;
                    let mut events: Vec<AssistantEvent> = std::mem::take(&mut self.notices)
                        .into_iter()
                        .chain(limited)
                        .map(|notice| AssistantEvent::new(AssistantEventKind::Notice, Some(notice)))
                        .collect();
                    // The Antigravity CLI ends a turn at a refused tool, and says success: without
                    // this the person sees an empty answer, and nobody sees why.
                    if event.kind == DENIED_EVENT {
                        let tools = event.text.as_deref().unwrap_or("a tool");
                        tracing::info!(
                            "assistant conversation {}: its harness refused calls of {tools}",
                            conversation_digest(&self.conversation_id)
                        );
                        events.push(AssistantEvent::new(
                            AssistantEventKind::Notice,
                            Some(format!(
                                "Moneypenny's agent was refused {tools}, which may have ended \
                                 this answer early."
                            )),
                        ));
                    }
                    if event.kind == "completed" || cancelled {
                        self.turn_cost = 0;
                        self.over_budget = false;
                        // The work is saved before the turn is reported over, so the next
                        // message's turn starts from it.
                        events.extend(self.end_turn(false));
                        self.file_context(run_id.as_ref());
                        self.touched = false;
                        self.flags.busy.store(false, Ordering::Release);
                        if let Ok(mut last) = self.flags.last_active.lock() {
                            *last = Instant::now();
                        }
                        stopped = self.flags.interrupting.swap(false, Ordering::AcqRel);
                    }
                    let shown = if stopped {
                        Some(AssistantEvent::new(AssistantEventKind::Interrupted, None))
                    } else if cancelled {
                        events.push(AssistantEvent::new(
                            AssistantEventKind::Notice,
                            Some(
                                "Moneypenny's agent ended this answer early, as some agents do \
                                 when a tool they asked for is refused."
                                    .to_owned(),
                            ),
                        ));
                        Some(AssistantEvent::new(AssistantEventKind::Completed, None))
                    } else {
                        translate(&event)
                    };
                    events.extend(shown.map(|mut shown| {
                        if shown.kind == AssistantEventKind::Tool {
                            shown.shared = shared;
                        }
                        shown
                    }));
                    if event.kind == LIMIT_EVENT
                        && account_is_out(&event)
                        && let Some(mut step) = self.plan_move(run_id.as_ref())
                    {
                        // Told only if no route can take the message.
                        step.held = events.split_off(prepared.min(events.len()));
                        self.moving = Some(step);
                    }
                    if !events.is_empty() {
                        self.send(run_id.as_ref(), events);
                    }
                    if ended {
                        break Some("the harness stopped".to_owned());
                    }
                }
                Ok(None) => {
                    let idle = self.idle.get();
                    let past = |since: Instant| idle.is_some_and(|idle| since.elapsed() >= idle);
                    let quiet = self.flags.last_active.lock().is_ok_and(|last| past(*last));
                    if !self.flags.busy.load(Ordering::Acquire) {
                        if quiet {
                            break Some("idle".to_owned());
                        }
                    } else if quiet && past(heard) {
                        // A harness that hangs while answering would hold its slot for good.
                        let reason = format!(
                            "the assistant harness wrote nothing for {} while answering; it \
                             was closed",
                            self.idle
                        );
                        self.send(
                            run_id.as_ref(),
                            vec![AssistantEvent::new(
                                AssistantEventKind::Failed,
                                Some(reason),
                            )],
                        );
                        break Some("the harness stopped answering".to_owned());
                    }
                }
                Err(error) => {
                    self.send(
                        run_id.as_ref(),
                        vec![AssistantEvent::new(
                            AssistantEventKind::Failed,
                            Some(error.to_string()),
                        )],
                    );
                    break Some("the harness failed".to_owned());
                }
            }
        };
        self.flags.alive.store(false, Ordering::Release);
        if let Ok(run) = self.run.read() {
            let _ = run.close();
        }
        // Before it leaves `live`: the next harness of this conversation claims under this name.
        credentials::release(&self.state, &self.run_name);
        // What the closed harness left is saved before its directory goes, and later commits
        // go to clones of their own.
        let saved = self.end_turn(true);
        if !saved.is_empty() {
            self.send(run_id.as_ref(), saved);
        }
        // Before its directory goes: the harness may keep its record there.
        self.file_context(run_id.as_ref());
        // A conversation the desk remembers keeps its configuration directory, which holds the
        // transcript its next message resumes from, until the desk forgets the conversation.
        let keep_config = self
            .known
            .lock()
            .is_ok_and(|known| known.contains_key(&self.conversation_id));
        remove_area(&self.area, self.remove_retry, keep_config);
        // Before it leaves `live`: a message waiting for this harness to go then finds this report.
        // A conversation whose message moves on is not closed.
        if self.moving.is_none() {
            self.send(
                run_id.as_ref(),
                vec![AssistantEvent::new(AssistantEventKind::Closed, reason)],
            );
        }
        if let Ok(mut live) = self.live.lock()
            && live
                .get(&self.conversation_id)
                .is_some_and(|entry| Arc::ptr_eq(&entry.flags, &self.flags))
        {
            let _closed = live.remove(&self.conversation_id);
            #[cfg(feature = "cables-mcp")]
            if let Some(cables) = _closed.and_then(|closed| closed.cables)
                && cables.holds_cables()
            {
                cables.stop_serving();
                if let Ok(mut left) = self.left_held.lock() {
                    left.insert(self.conversation_id.clone(), cables);
                }
            }
        }
        self.outbox.closed(&self.conversation_id);
        if let Some(step) = self.moving.take() {
            step.spawn();
        }
    }

    /// Takes the turn's message from the harness that met a limit to send it to the next route,
    /// when the turn showed the person nothing, called no tool, and no Stop or close is asked:
    /// then no tool acted and no part of an answer was seen. `None` leaves the limit as it is.
    fn plan_move(&self, run_id: Option<&RunId>) -> Option<relay::Step> {
        let route = self.route.clone()?;
        if self.touched
            || self.flags.stop.load(Ordering::Acquire)
            || self.flags.interrupting.load(Ordering::Acquire)
            || self.stopping.load(Ordering::Acquire)
        {
            return None;
        }
        let desk = self.desk.upgrade()?;
        let walk = desk.moves.enter(&self.conversation_id);
        if walk.stopped() {
            return None;
        }
        // Taken with the flag set, so a message either joined the turn first (and nothing is
        // sent again) or waits for the move.
        let job = {
            let mut turn = self.flags.turn.lock().ok()?;
            let job = turn.take()?;
            self.flags.moving.store(true, Ordering::Release);
            job
        };
        Some(relay::Step {
            desk,
            runtime: self.runtime.clone(),
            job,
            failed: self.tried.clone(),
            route,
            held: Vec::new(),
            run_id: run_id.map(|id| id.as_str().to_owned()),
            walk,
        })
    }

    /// Counts what `event` reports against the account the harness holds, and at a provider's
    /// limit marks it, so another route is taken. What the person should know of that when the
    /// turn ends there, for a routed Agent.
    fn count(&mut self, event: &AgentEvent) -> Option<String> {
        accounts::observe_quota(
            &self.state,
            &self.run_name,
            crate::directorates::medical::usage::buckets_of(event),
        );
        if let Some(reported) = crate::directorates::medical::usage::spend_of(event) {
            let delta = self.usage.observe(reported);
            self.unreported_tokens
                .set(self.unreported_tokens.get().saturating_add(delta.tokens()));
            self.unreported_cost.set(
                self.unreported_cost
                    .get()
                    .saturating_add(delta.cost_micro_usd),
            );
            self.turn_cost = self.turn_cost.saturating_add(delta.cost_micro_usd);
            accounts::record_usage(&self.state, &self.run_name, delta.tokens());
        }
        let over = self.stop_over_budget();
        if event.kind != LIMIT_EVENT || !account_is_out(event) {
            return over;
        }
        let holder = Holder {
            id: &self.run_name,
            operation: None,
        };
        if let Some(hit) = event.limit.as_ref().filter(|hit| crate::needs_sign_in(hit)) {
            let (account, _) = accounts::mark_sign_in_needed(
                &self.state,
                holder,
                hit.text
                    .as_deref()
                    .unwrap_or("the provider refused the login"),
            )?;
            tracing::info!(
                "assistant conversation {}: account {account} needs a sign-in: {}",
                conversation_digest(&self.conversation_id),
                event.text.as_deref().unwrap_or_default()
            );
            let route = self.route.as_ref()?;
            return Some(format!(
                "Moneypenny's route {route} needs its account signed in again: your next \
                 message {}.",
                self.next_goes_to(route)
            ));
        }
        let fallback = self.outbox.desk().limit_fallback.0.as_secs();
        let resets_at = event.limit.as_ref().and_then(|limit| {
            crate::directorates::m::limits::lifts_at(self.state.clock.now(), limit)
        });
        let (account, _, until) = accounts::mark_limited(&self.state, holder, resets_at, fallback)?;
        tracing::info!(
            "assistant conversation {}: account {account} is limited until {until} (Unix \
             seconds): {}",
            conversation_digest(&self.conversation_id),
            event.text.as_deref().unwrap_or_default()
        );
        let route = self.route.as_ref()?;
        Some(format!(
            "Moneypenny's route {route} is out of quota: your next message {}.",
            self.next_goes_to(route)
        ))
    }

    /// What the next message does after `route`'s account stopped.
    fn next_goes_to(&self, route: &RouteRef) -> &'static str {
        let another_account =
            self.state
                .roster
                .agent(None, &self.agent_id)
                .ok()
                .and_then(|agent| {
                    let route = agent.route_named(route)?;
                    Some(accounts::room_for(
                        &self.state,
                        None,
                        &agent.on_route(&route),
                    ))
                })
                == Some(true);
        if another_account {
            "goes on with another account of that route"
        } else {
            "takes another route if one has room"
        }
    }

    /// Stops the turn under way once it has spent more than `[assistant.limits]
    /// turn_cost_micro_usd`, and says so to the person.
    fn stop_over_budget(&mut self) -> Option<String> {
        let bound = self.outbox.limits().turn_cost_micro_usd.get()?;
        if self.over_budget || self.turn_cost <= bound || !self.flags.busy.load(Ordering::Acquire) {
            return None;
        }
        self.over_budget = true;
        self.flags.interrupting.store(true, Ordering::Release);
        if let Ok(run) = self.run.read() {
            let _ = run.interrupt();
        }
        let usd = crate::directorates::medical::usage::usd_text;
        Some(format!(
            "This answer used its budget (${} of ${}) and was stopped. Ask for less at a time, or \
             ask an administrator to raise the turn budget.",
            usd(self.turn_cost),
            usd(bound)
        ))
    }

    /// A conversation that filled its model's window, shortened in the running harness (compacted,
    /// else cleared) and the message of the turn sent again: what the person is told, or `None`
    /// when the Station is set to start a fresh harness, the harness can do neither, the turn
    /// joined more than one message, or the message carries images.
    fn shorten_for_window(&mut self) -> Option<String> {
        let mode = self.state.station.limits().harness.compaction;
        let job = self.flags.turn.lock().ok()?.clone()?;
        if mode == crate::station::limits::CompactionMode::Fresh
            || !job.images.is_empty()
            || job.message.starts_with(CONTENT_PREFIX)
        {
            return None;
        }
        let done = {
            let run = self.run.read().ok()?;
            let usage = &mut self.usage;
            let declared = self
                .launched
                .harness
                .session_commands(&self.launched.handler);
            let plan = super::super::compaction::Plan {
                declared: &declared,
                mode,
                size: None,
                limit: None,
                pending_end: true,
                wait: self.state.station.limits().harness.compact_wait.get(),
            };
            super::super::compaction::shorten(
                &**run,
                &plan,
                |event| {
                    if let Some(spend) = crate::directorates::medical::usage::spend_of(event) {
                        usage.observe(spend);
                    }
                },
                || self.stopping.load(Ordering::Acquire),
            )
        };
        let done = match done {
            Ok(done) => done,
            Err(refused) => {
                tracing::warn!(
                    "assistant conversation {}: its window filled and the harness could not shorten it: {}",
                    conversation_digest(&self.conversation_id),
                    refused.reasons.join("; ")
                );
                return None;
            }
        };
        let text = match (done.step, &job.recap) {
            (super::super::compaction::Step::Cleared, Some(recap)) => {
                format!(
                    "{recap}

{}",
                    job.message
                )
            }
            _ => job.message.clone(),
        };
        let sent = self
            .run
            .read()
            .ok()?
            .send_message(AgentMessage { text })
            .is_ok();
        let says = done.says();
        tracing::info!(
            "assistant conversation {}: its window filled; {says}",
            conversation_digest(&self.conversation_id)
        );
        sent.then(|| {
            format!("Moneypenny's conversation filled her model's context window: {says}. She is answering again.")
        })
    }

    /// Replaces a resumed harness that failed with `failure` by one started afresh (with the
    /// conversation's recap), after closing it. The failure goes to the Station's log; `Err`
    /// says why neither runs, for the conversation.
    fn start_afresh(&mut self, fallback: Fallback, failure: &str) -> Result<(), String> {
        report_resume_failure(&self.conversation_id, &fallback.resumed, failure);
        let mut run = self
            .run
            .write()
            .map_err(|_| "assistant Run lock failed".to_owned())?;
        let _ = run.close();
        match fallback
            .harness
            .start(&fallback.handler, &fallback.settings, fallback.start)
        {
            Ok(started) => {
                *run = started;
                self.usage = UsageTracker::default();
                *self.continued.borrow_mut() = Some(Continuation {
                    earlier: fallback.resumed,
                    why: failure.to_owned(),
                });
                Ok(())
            }
            Err(error) => Err(format!(
                "resuming the conversation's Run failed ({failure}), and starting afresh \
                 failed too: {error}"
            )),
        }
    }

    /// Files the context of Run `run_id` as it stands: the harness's record
    /// where its handler names one, else the events this harness reported.
    fn file_context(&self, run_id: Option<&RunId>) {
        let Some(run_id) = run_id else {
            return;
        };
        let launched = &self.launched;
        let record = launched.harness.record(
            &launched.handler,
            &launched.settings,
            RunRecordQuery {
                run_id: run_id.as_str().to_owned(),
                working_directory: self.area.clone(),
                environment: launched.environment.clone(),
            },
        );
        super::super::contexts::file(
            &self.state,
            ContextOwner::Conversation {
                conversation: self.conversation_id.clone(),
            },
            run_id.as_str(),
            &launched.handler,
            record,
            &self.tape,
        );
    }

    /// Ends the workspace's turn, and with `closing` the workspace: the events saying what should
    /// be known.
    fn end_turn(&self, closing: bool) -> Vec<AssistantEvent> {
        let Some(workspace) = &self.workspace else {
            return Vec::new();
        };
        let Ok(mut workspace) = workspace.lock() else {
            return vec![AssistantEvent::new(
                AssistantEventKind::Notice,
                Some("Moneypenny's workspace could not be saved: its lock failed.".to_owned()),
            )];
        };
        let notices = if closing {
            workspace.close()
        } else {
            workspace.end_turn()
        };
        notices
            .into_iter()
            .map(|notice| AssistantEvent::new(AssistantEventKind::Notice, Some(notice)))
            .collect()
    }

    /// Uploads the files of each `publish_page` call of `event` that names a `path`, to
    /// Universal Exports, which holds the page; a call that cannot be read is refused there
    /// with the reason. The upload runs on its own thread: reading and sending a page does not
    /// hold up the harness's events.
    fn publish_pages(&self, event: &AgentEvent) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        for path in Workspace::page_calls(event.data.as_deref()) {
            let (workspace, exports) = (workspace.clone(), self.exports.clone());
            let conversation = self.conversation_id.clone();
            let digest = page_call_digest(&path);
            let spawned = std::thread::Builder::new()
                .name("ai6-assistant-page".to_owned())
                .spawn(move || {
                    let files = match workspace.lock() {
                        Ok(workspace) => workspace.page_files(&path),
                        Err(_) => Err("the workspace is not available".to_owned()),
                    };
                    let manifest = files.and_then(|files| {
                        let mut manifest = Vec::new();
                        for (file, bytes) in files {
                            exports.upload_page_file(&conversation, &digest, &file.path, bytes)?;
                            manifest.push(file);
                        }
                        Ok(manifest)
                    });
                    if let Err(reason) = exports.finish_page(&conversation, &digest, manifest) {
                        tracing::info!(
                            "assistant conversation {}: a page was not published: {reason}",
                            conversation_digest(&conversation)
                        );
                    }
                });
            if let Err(error) = spawned {
                tracing::warn!(%error, "assistant page upload could not start");
            }
        }
    }

    /// What each shared change `event` calls was made from, for its [`AssistantEventKind::Tool`] event to
    /// carry; none without a workspace.
    fn shared_bases(&self, event: &AgentEvent) -> Vec<AssistantSharedBase> {
        self.workspace
            .as_ref()
            .and_then(|workspace| workspace.lock().ok())
            .map(|workspace| workspace.shared_bases(event.data.as_deref()))
            .unwrap_or_default()
    }

    fn remember(&self, run_id: &str) {
        if let Ok(mut known) = self.known.lock() {
            let room = self.outbox.desk().known;
            if !known.contains_key(&self.conversation_id) {
                // Forget arbitrary ones; a forgotten conversation starts afresh.
                while !room.allows(known.len() + 1)
                    && let Some(first) = known.keys().next().cloned()
                {
                    known.remove(&first);
                    // Its transcript can no longer be resumed from, so it goes too.
                    if let Some(root) = Path::new(&self.area).parent()
                        && let Some(config) = config_dir(&root.join(conversation_digest(&first)))
                    {
                        remove_tree(&config, self.remove_retry);
                    }
                }
                if !room.allows(known.len() + 1) {
                    return;
                }
            }
            known.insert(
                self.conversation_id.clone(),
                (run_id.to_owned(), self.route.clone()),
            );
        }
    }

    fn send(&self, run_id: Option<&RunId>, mut events: Vec<AssistantEvent>) {
        // First of the events: the earlier Run stays on record beside the new one.
        if let Some(continued) = self.continued.borrow_mut().take() {
            let mut event = AssistantEvent::new(AssistantEventKind::Continued, Some(continued.why));
            event.continues = Some(continued.earlier);
            events.insert(0, event);
        }
        let run = AssistantRun {
            account: accounts::held(&self.state, &self.run_name),
            model: self.model.clone(),
            tokens: Some(self.unreported_tokens.take()).filter(|tokens| *tokens > 0),
            cost_micro_usd: Some(self.unreported_cost.take()).filter(|cost| *cost > 0),
        };
        self.outbox.send(AssistantReport {
            route: run_id.and(self.route.clone()),
            run: (run != AssistantRun::default()).then_some(run),
            station_id: self.station_id.clone(),
            conversation_id: self.conversation_id.clone(),
            job_id: None,
            run_id: run_id.map(|id| id.as_str().to_owned()),
            events,
        });
    }
}

/// Whether `event` shows the person part of an answer or calls a tool, which may have acted.
fn shows_the_person(event: &AgentEvent) -> bool {
    match event.kind.as_str() {
        "text" => event
            .text
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty()),
        "tool" | "blocked" => true,
        _ => !event.tools.is_empty(),
    }
}

/// The provider-neutral event for a handler's event, or `None` for one the conversation
/// does not show (a harness's own bookkeeping).
fn translate(event: &AgentEvent) -> Option<AssistantEvent> {
    let kind = match event.kind.as_str() {
        "text" => AssistantEventKind::Text,
        "tool" => AssistantEventKind::Tool,
        "completed" => AssistantEventKind::Completed,
        "failed" => AssistantEventKind::Failed,
        LIMIT_EVENT => AssistantEventKind::Limit,
        _ => return None,
    };
    // A piece of an answer that is only white space may be the break between two paragraphs.
    let text = event.text.clone().filter(|text| match kind {
        AssistantEventKind::Text => !text.is_empty(),
        _ => !text.trim().is_empty(),
    });
    if kind == AssistantEventKind::Text && text.is_none() {
        return None;
    }
    let mut translated = AssistantEvent::new(kind, text);
    translated.tools = event.tools.clone();
    Some(translated)
}

/// Logs that the conversation's Run `resumed` could not be resumed and that its
/// harness starts afresh with the conversation's recap.
pub(super) fn report_resume_failure(conversation: &str, resumed: &str, error: &str) {
    tracing::warn!(
        "assistant conversation {}: resuming Run {resumed} failed, so it \
         starts afresh with its recap: {error}",
        conversation_digest(conversation)
    );
}

/// The directory groups `job`'s person is capped by under `settings`: the job's own list, or
/// none when the roster has no group table; `Err` when it has one and the job carries no list
/// (the gateway did not resolve the person's groups), so the Station refuses rather than skip
/// a narrowing and widen.
pub(super) fn job_groups<'a>(
    job: &'a AssistantJob,
    settings: &AssistantSettings,
) -> Result<&'a [String], String> {
    match (&job.groups, settings.has_group_narrowing()) {
        (Some(groups), _) => Ok(groups.as_slice()),
        (None, false) => Ok(&[]),
        (None, true) => Err(
            "this Station's roster narrows scripts, network and skills by directory group, but \
             the job carries no group membership, so nothing was done"
                .to_owned(),
        ),
    }
}

/// A file-safe name for a conversation, the same on every Station.
pub(super) fn conversation_digest(conversation: &str) -> String {
    sha256_hex(conversation.as_bytes())[..32].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_that_is_only_white_space_is_passed_on_and_an_empty_one_is_not() {
        let piece = |text: &str| translate(&AgentEvent::new("text", Some(text.to_owned())));
        assert_eq!(piece("\n\n").unwrap().text.as_deref(), Some("\n\n"));
        assert!(piece("").is_none());
    }
}
