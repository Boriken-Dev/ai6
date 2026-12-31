//! A Run's Claude Code process: what it is sent, and its lines read into events.

use super::*;

/// The usage a `result` event reports: `usage` token counts and `total_cost_usd`, both
/// running totals for the Claude Code process.
fn decode_usage(line: &StreamLine) -> Option<Spend> {
    if line.kind_text()? != "result" {
        return None;
    }
    let (counts, cost) = line.spend()?;
    let mut spend = Spend::new("");
    spend.input = counts.input;
    spend.output = counts.output;
    spend.cache_read = counts.cache_read;
    spend.cache_write = counts.cache_write;
    spend.cost_micro_usd = cost.map(micro_usd);
    Some(spend)
}

/// What an event tells of the account's usage: the Claude Code process's running spend on a
/// `result`, and the window of a `rate_limit_event`.
pub(super) fn decode_report(line: &StreamLine) -> Option<UsageReport> {
    let spend = decode_usage(line);
    let buckets = decode_quota(line);
    if spend.is_none() && buckets.is_empty() {
        return None;
    }
    let mut report = UsageReport::new();
    report.spend = spend;
    report.buckets = buckets;
    Some(report)
}

/// What a cancelled turn says when the message was taken back before Claude Code started it.
const TAKEN_BACK: &str = "the message was taken back before Claude Code started it";

/// The event of a `result` line, until the driver says which turn it ended, and the HTTP status the line gave.
struct Held {
    event: AgentEvent,
    status: Option<u64>,
}

/// Whether a limit the plugin reported is one the turn's own result line bears out: a report is advice, which anything
/// that can read the listener's token could post, so a failure the stream gives another status is no such limit.
fn corroborated(hit: &LimitHit, status: Option<u64>) -> bool {
    matches!(
        (&hit.kind, status),
        (Some(LimitKind::RateLimit), Some(429))
            | (Some(LimitKind::Credit), Some(402))
            | (Some(LimitKind::Unclassified), Some(401 | 403))
            | (Some(LimitKind::ContextWindow), Some(400))
    )
}

/// Whether the Run's Claude Code is placed on a Theater, so it runs away from the handler's own host.
pub(super) fn on_a_theater(environment: &BTreeMap<String, String>) -> bool {
    environment
        .keys()
        .any(|name| name.starts_with("AI6_THEATER_"))
}

/// What the running turn was told on top of what began it.
#[derive(Default)]
struct Steering {
    /// A turn is running.
    open: bool,
    /// The words written into it that Claude Code has not taken, as (ID, text).
    waiting: Vec<(String, String)>,
    /// How many of them waited when a `result` was last held over for them.
    held_over: Option<usize>,
}

/// The kind of the event that stands for a `result` after which Claude Code still has words to take,
/// which it runs as a turn of its own: the Run's turn goes on.
const TURN_GOES_ON: &str = "claude.turn_goes_on";

/// What a Run's reader thread and its caller share.
pub(super) struct Shared {
    steering: Mutex<Steering>,
    pub(super) events: Mutex<VecDeque<AgentEvent>>,
    arrived: Condvar,
    /// The provider ID, once Claude has reported it.
    run_id: Mutex<Option<RunId>>,
    /// The session a resumed launch must report, until a clear the Station asked for gives the
    /// Run another.
    expected_run_id: Mutex<Option<RunId>>,
    /// Set when the Station asked for a clear, until Claude Code's `conversation_reset` answers it.
    clear_asked: AtomicBool,
    /// Why the Run ended on a line Claude wrote, for the caller of `next_event` to be told once.
    refused: Mutex<Option<ProviderError>>,
    /// For a restricted (answer-only or assistant) Run, what it may call.
    restricted: Option<Allowed>,
    /// Set once a restricted Run called a tool it may not, and was ended: nothing it
    /// wrote after that is read.
    tripped: AtomicBool,
    /// Set once the end of Claude Code was reported as a `failed` event, or needs none.
    ended_reported: AtomicBool,
    /// Set when the hook plugin is on: the plugin says why a turn failed, and the reason may be a limit.
    pub(super) holds_failures: AtomicBool,
    /// The event of the last `result` line, until the driver says whether it ended the turn that was asked for or one
    /// Claude Code began by itself.
    held: Mutex<Option<Held>>,
    /// The servers the Run's loadout grants, checked against what Claude Code's `init` reports.
    pub(super) granted: Mutex<RunLoadout>,
    link: Arc<Link>,
}

impl Shared {
    pub(super) fn new(
        restricted: Option<Allowed>,
        expected_run_id: Option<RunId>,
        link: Arc<Link>,
    ) -> Self {
        Self {
            steering: Mutex::default(),
            events: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            run_id: Mutex::new(None),
            expected_run_id: Mutex::new(expected_run_id),
            clear_asked: AtomicBool::new(false),
            refused: Mutex::new(None),
            restricted,
            tripped: AtomicBool::new(false),
            ended_reported: AtomicBool::new(false),
            holds_failures: AtomicBool::new(false),
            held: Mutex::new(None),
            granted: Mutex::new(RunLoadout::default()),
            link,
        }
    }

    /// Checks Claude Code's own report of its MCP servers (`system/init`) against the loadout's.
    ///
    /// A granted server that is absent or not `connected` ends Claude Code at once, before its
    /// first model request, with a `failed` event naming the server and Claude Code's words; an
    /// `optional` one is told as a [`ai6::SERVER_OPTIONAL_MISSING`] event and the Run goes on.
    /// `false` ends the Run.
    fn servers_attached(&self, reported: &[ai6::ServerReport]) -> bool {
        let checked = match self.granted.lock() {
            Ok(granted) if !granted.mcp_servers.is_empty() => granted.verify_attached(reported),
            _ => return true,
        };
        match checked {
            Ok(optional) => {
                for line in optional {
                    self.push(event(ai6::SERVER_OPTIONAL_MISSING, Some(line)));
                }
                true
            }
            Err(reason) => {
                eprintln!("ai6: {reason}");
                self.link.kill();
                self.tripped.store(true, Ordering::Release);
                self.ended_reported.store(true, Ordering::Release);
                self.push(event("failed", Some(reason)));
                false
            }
        }
    }

    pub(super) fn push(&self, event: AgentEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push_back(event);
            self.arrived.notify_all();
        }
    }

    /// The `failed` event that ends a restricted Run whose `seen` event calls a tool outside
    /// its servers (`mcp__<server>__<tool>`) and the built-in tools its mode offers, after
    /// closing it; `None` when it calls none. The flags it was started with are meant to make
    /// this impossible; this backs them up. Which paths, commands and hosts a built-in tool may
    /// reach is the permission rules' and the sandbox's to enforce.
    pub(super) fn tripped(&self, seen: &AgentEvent, line: &StreamLine) -> Option<AgentEvent> {
        let allowed = self.restricted.as_ref()?;
        let mut forbidden = seen
            .tools
            .iter()
            .filter(|tool| {
                !(allowed
                    .servers
                    .iter()
                    .any(|server| tool.starts_with(&format!("mcp__{server}__")))
                    || allowed.builtins.iter().any(|builtin| builtin == *tool))
            })
            .cloned()
            .collect::<Vec<_>>();
        for block in unexpected_blocks(line) {
            if !forbidden.contains(&block) {
                forbidden.push(block);
            }
        }
        if forbidden.is_empty() {
            return None;
        }
        let reason = format!(
            "the restricted Claude Code Run called {}, which it may not use; the Run \
             was ended",
            forbidden.join(", ")
        );
        eprintln!("ai6: {reason}");
        self.link.kill();
        self.tripped.store(true, Ordering::Release);
        self.ended_reported.store(true, Ordering::Release);
        Some(event("failed", Some(reason)))
    }

    /// Takes one line Claude Code wrote, before the driver reads it; `false` ends Claude Code.
    pub(super) fn line(
        &self,
        line: &StreamLine,
        limit: impl FnOnce() -> Option<LimitHit>,
        refusal: impl FnOnce() -> Option<String>,
    ) -> bool {
        // The driver tells how a line ended a turn before it reads the next: a `result` it said nothing of ended none.
        self.own_turn_over();
        if self.tripped.load(Ordering::Acquire) {
            return false;
        }
        if let Some(id) = line.session_id.text() {
            let run_id = match RunId::try_from(id.to_string()) {
                Ok(run_id) => run_id,
                Err(error) => return self.refuse(refuse(Status::GUATIAO_ERR_BAD_VALUE, error)),
            };
            let different = self
                .expected_run_id
                .lock()
                .map(|expected| {
                    expected
                        .as_ref()
                        .is_some_and(|expected| expected != &run_id)
                })
                .unwrap_or(false);
            // Kept even when it is the wrong one: `run_id` is how the Station learns that.
            if let Ok(mut known) = self.run_id.lock() {
                *known = Some(run_id);
            }
            if different {
                return self.refuse(refuse(
                    Status::GUATIAO_ERR_BAD_VALUE,
                    "Claude resumed a different Run than requested",
                ));
            }
        }
        let kind = line.kind_text();
        // The clear the Station asked for makes a new session: the next id is the Run's.
        if kind == Some("conversation_reset")
            && self.clear_asked.swap(false, Ordering::AcqRel)
            && let Ok(mut expected) = self.expected_run_id.lock()
        {
            *expected = None;
        }
        if kind == Some("control_response") {
            control_answered(line);
        }
        if let Some(reported) = line.mcp_reports()
            && !self.servers_attached(&reported)
        {
            return false;
        }
        if let Some(changed) = session_event(line) {
            self.push(changed);
            return true;
        }
        if kind == Some("user") && line.is_replay.copied() == Some(true) {
            self.replayed(line);
        }
        if matches!(kind, Some("user" | "control_response")) {
            return true;
        }
        let text = self
            .link
            .last
            .lock()
            .map(|last| last.clone())
            .unwrap_or_default();
        if let Some(event) = decode_event(line, text, limit, refusal) {
            if let Some(ended) = self.tripped(&event, line) {
                self.push(ended);
                return false;
            }
            if let Some(denied) = decode_denials(line) {
                self.push(denied);
            }
            if line.kind_text() == Some("result")
                && let Ok(mut held) = self.held.lock()
            {
                *held = Some(Held {
                    event,
                    status: line.api_error_status.copied(),
                });
            } else {
                self.push(event);
            }
        }
        true
    }

    fn take_held(&self) -> Option<Held> {
        self.held.lock().ok().and_then(|mut held| held.take())
    }

    /// Reports a `result` that ended a turn Claude Code began by itself, when one is held.
    fn own_turn_over(&self) {
        if let Some(held) = self.take_held() {
            self.own_turn(held);
        }
    }

    /// Reports `held` as an event that ends nothing.
    fn own_turn(&self, held: Held) {
        self.push(AgentEvent {
            kind: OWN_TURN_EVENT.to_owned(),
            limit: None,
            ..held.event
        });
    }

    /// Claude Code wrote a message back: words that waited are in the turn now.
    fn replayed(&self, line: &StreamLine) {
        let Some(said) = line.said() else {
            return;
        };
        let taken = self.steering.lock().ok().and_then(|mut steering| {
            let at = steering
                .waiting
                .iter()
                .position(|(_, text)| *text == said)?;
            Some(steering.waiting.remove(at).0)
        });
        if let Some(id) = taken {
            self.push(event(ai6::TAKEN_EVENT, Some(id)));
        }
    }

    /// Whether the turn goes on past the `result` that `end` came from, for words Claude Code has
    /// not taken yet; else the turn is over. It goes on again only while it takes some of them.
    fn goes_on(&self, end: &TurnEnd) -> bool {
        let Ok(mut steering) = self.steering.lock() else {
            return false;
        };
        let waiting = steering.waiting.len();
        let goes_on = waiting > 0
            && matches!(end, TurnEnd::Stopped { stop, .. } if *stop != Stop::Cancelled)
            && steering.held_over.is_none_or(|before| waiting < before);
        if goes_on {
            steering.held_over = Some(waiting);
        } else {
            *steering = Steering::default();
        }
        goes_on
    }

    /// Reports the turn that was asked for as the driver now says it ended: as its line said, but for a failure the
    /// plugin's `StopFailure` states as a limit (a billing or authentication failure, a context window).
    fn settle(&self, end: &TurnEnd) {
        if self.goes_on(end) {
            if let Some(Held { event, .. }) = self.take_held() {
                self.push(AgentEvent {
                    kind: TURN_GOES_ON.to_owned(),
                    text: None,
                    ..event
                });
            }
            return;
        }
        let Some(Held {
            event: failed,
            status,
        }) = self.take_held()
        else {
            // A message taken back before it started gets no `result`.
            if matches!(
                end,
                TurnEnd::Stopped {
                    stop: Stop::Cancelled,
                    ..
                }
            ) {
                self.push(event(CANCELLED_EVENT, Some(TAKEN_BACK.to_owned())));
            }
            return;
        };
        let TurnEnd::Limited(hit) = end else {
            self.push(failed);
            return;
        };
        if failed.kind != "failed"
            || !self.holds_failures.load(Ordering::Acquire)
            || !corroborated(hit, status)
        {
            self.push(failed);
            return;
        }
        let (limit, text) = stated_limit(hit.clone());
        self.push(AgentEvent {
            kind: LIMIT_EVENT.to_owned(),
            text: text.or(failed.text),
            data: failed.data,
            limit: Some(limit),
            tools: Vec::new(),
            report: failed.report,
        });
    }

    /// Queues a report of the turn's facts. Each holds all the harness knows of the turn so far, so one still waiting
    /// is replaced by the newer: the queue holds at most one per turn, whatever is posted.
    fn push_facts(&self, event: AgentEvent) {
        if let Ok(mut events) = self.events.lock() {
            match events
                .iter_mut()
                .find(|queued| queued.kind == ai6::TURN_FACTS_EVENT)
            {
                Some(queued) => *queued = event,
                None => events.push_back(event),
            }
            self.arrived.notify_all();
        }
    }

    /// Ends the Run on a line it should not have written; the caller of `next_event` is told why.
    fn refuse(&self, error: ProviderError) -> bool {
        if let Ok(mut refused) = self.refused.lock() {
            refused.get_or_insert(error);
        }
        self.ended_reported.store(true, Ordering::Release);
        // Waking the caller is how it learns.
        if let Ok(_events) = self.events.lock() {
            self.arrived.notify_all();
        }
        false
    }

    /// A prompt is about to begin a turn.
    fn begins(&self) {
        if let Ok(mut steering) = self.steering.lock() {
            *steering = Steering {
                open: true,
                ..Steering::default()
            };
        }
    }

    /// Takes what the driver tells of Claude Code.
    pub(super) fn tell(&self, told: ClaudeEvent) -> bool {
        match told {
            ClaudeEvent::Output(text) => self.push(AgentEvent {
                kind: "output".to_owned(),
                text: Some(text),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            }),
            ClaudeEvent::TurnMeta(meta) => {
                let facts = ai6::TurnFacts::from_meta(&meta);
                if !facts.is_empty() {
                    self.push_facts(facts.event());
                }
            }
            ClaudeEvent::TurnEnd(end) => self.settle(&end),
            ClaudeEvent::OwnTurnEnd(_) => self.own_turn_over(),
            ClaudeEvent::Exited(reason) => {
                // A turn held for its reason ends with what its line said, before the Run does.
                match self.take_held() {
                    Some(held) if held.event.kind == "failed" => self.push(held.event),
                    Some(held) => self.own_turn(held),
                    None => {}
                }
                self.ended(&reason);
            }
            _ => {}
        }
        true
    }

    /// The end of Claude Code ends the Run once, with the reason.
    pub(super) fn ended(&self, reason: &str) {
        if !self.ended_reported.swap(true, Ordering::AcqRel) {
            let reason = polished(reason);
            eprintln!("ai6: {reason}");
            self.push(event("failed", Some(reason)));
        }
    }
}

/// A started Claude Code, as one of AI6's Runs.
pub(super) struct ClaudeRun {
    /// `None` for a Claude Code that ended before it was started: its Run only reports that.
    pub(super) session: Option<Session>,
    pub(super) shared: Arc<Shared>,
    /// Holds the Run's private directory until the Run is dropped.
    pub(super) _private: Option<tempfile::TempDir>,
}

impl ClaudeRun {
    fn command(&self, command: &SessionCommand) -> Result<(), ProviderError> {
        // A resumed Run holds the session it was asked for; a clear gives it another, which is
        // then the one it holds.
        if *command == SessionCommand::Clear {
            self.shared.clear_asked.store(true, Ordering::Release);
        }
        self.shared.begins();
        match &self.session {
            Some(session) => session
                .prompt(&[Content::Text(command_text(command))])
                .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error)),
            None => Ok(()),
        }
    }

    /// Writes `steer` into the running turn. With none running, or when it cannot be written,
    /// nothing is said of it and the Station gives it again.
    fn steer(&self, steer: ai6::Steer) {
        let Some(session) = &self.session else {
            return;
        };
        // Listed before it is written, so the `result` that follows is held over for it. The lock
        // is not held while writing: the reader takes it under the driver's own.
        match self.shared.steering.lock() {
            Ok(mut steering) if steering.open => steering
                .waiting
                .push((steer.id.clone(), steer.text.clone())),
            _ => return,
        }
        if session.prompt(&contents(&steer.text)).is_err()
            && let Ok(mut steering) = self.shared.steering.lock()
        {
            steering.waiting.retain(|(id, _)| *id != steer.id);
        }
    }

    pub(super) fn send(&self, text: &str) -> Result<(), ProviderError> {
        self.shared.begins();
        match &self.session {
            Some(session) => session
                .prompt(&contents(text))
                .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error)),
            None => Ok(()),
        }
    }
}

/// The user message that asks Claude Code for `command`: its own slash command, which stream-json
/// input runs as a turn of its own (`/compact` ends in a `compact_boundary`, `/clear` in a
/// `conversation_reset`, each followed by a `result`).
fn command_text(command: &SessionCommand) -> String {
    match command {
        SessionCommand::Compact { focus } => {
            let focus = focus
                .as_deref()
                .map(|focus| focus.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|focus| !focus.is_empty());
            match focus {
                Some(focus) => format!("/compact {focus}"),
                None => "/compact".to_owned(),
            }
        }
        SessionCommand::Clear => "/clear".to_owned(),
    }
}

/// What a line of Claude Code's says of a conversation changing, as the event that reports
/// it: `system/compact_boundary` (with the tokens before and after), a `system/status` that
/// reports a compaction failed, and `conversation_reset`. Any other line is no change.
pub(super) fn session_event(line: &StreamLine) -> Option<AgentEvent> {
    let kind = line.kind_text()?;
    let subtype = line.subtype.text();
    match (kind, subtype) {
        ("system", Some("compact_boundary")) => {
            let meta = line.compaction();
            Some(
                SessionChange {
                    trigger: meta.trigger.text().map(str::to_owned),
                    tokens_before: meta.pre_tokens.copied(),
                    tokens_after: meta.post_tokens.copied(),
                    session_id: None,
                }
                .event(ai6::COMPACTED_EVENT, None),
            )
        }
        ("system", Some("status")) if line.compact_result.text() == Some("failed") => {
            let why = line
                .compact_error
                .text()
                .unwrap_or("Claude Code did not compact the conversation");
            Some(SessionChange::default().event(ai6::COMPACT_FAILED_EVENT, Some(why.to_owned())))
        }
        ("conversation_reset", _) => Some(
            SessionChange {
                trigger: line.trigger.text().map(str::to_owned),
                ..SessionChange::default()
            }
            .event(ai6::CLEARED_EVENT, None),
        ),
        _ => None,
    }
}

/// A message in AI6's content form as the driver's blocks: the images it carries, then its text.
fn contents(text: &str) -> Vec<Content> {
    match ai6::MessageContent::decode(text) {
        Some(content) => content
            .images
            .iter()
            .map(|image| Content::Image {
                mime_type: image.media_type.clone(),
                data: image.data.clone(),
            })
            .chain([Content::Text(content.text)])
            .collect(),
        None => vec![Content::Text(text.to_owned())],
    }
}

/// Logs a `control_response` that reports an error; a success needs nothing. Claude Code
/// 2.1.310 answers an interrupt with `success` (`{"still_queued":[]}`) even when no turn is
/// running, and a request it does not support with `error` and its reason.
fn control_answered(line: &StreamLine) {
    if let Some(error) = line.control_refusal() {
        eprintln!("ai6: Claude Code refused a control request: {error}");
    }
}

impl ai6::AgentSession for ClaudeRun {
    fn session_id(&self) -> Result<Option<String>, ProviderError> {
        Ok(lock(&self.shared.run_id)?.clone().map(String::from))
    }

    fn send_message(&self, message: AgentMessage) -> Result<(), ProviderError> {
        if let Some(steer) = ai6::Steer::decode(&message.text) {
            self.steer(steer);
            return Ok(());
        }
        match SessionCommand::parse(&message.text)
            .map_err(|why| refuse(Status::GUATIAO_ERR_BAD_VALUE, why))?
        {
            Some(command) => self.command(&command),
            None => self.send(&message.text),
        }
    }

    fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(0) as u64);
        let mut events = lock(&self.shared.events)?;
        loop {
            if let Some(event) = events.pop_front() {
                return Ok(Some(event));
            }
            if let Some(error) = lock(&self.shared.refused)?.take() {
                return Err(error);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            events = self
                .shared
                .arrived
                .wait_timeout(events, remaining)
                .map_err(|_| refuse(Status::GUATIAO_ERR_INTERNAL, "run lock was poisoned"))?
                .0;
        }
    }

    /// Stops the running turn with stream-json's `interrupt` control request, in the Agent
    /// SDK's shape; the `control_response` Claude answers with is read and dropped.
    fn interrupt(&self) -> Result<(), ProviderError> {
        // The driver takes back what Claude Code has not started, so nothing is waited for.
        if let Ok(mut steering) = self.shared.steering.lock() {
            steering.waiting.clear();
        }
        match &self.session {
            Some(session) => session
                .interrupt()
                .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error)),
            None => Ok(()),
        }
    }

    /// Ends Claude Code. The caller may remove the working directory next, which it holds until
    /// it has exited, so this waits for that.
    fn close(&self) -> Result<(), ProviderError> {
        // The exit this causes is no failure, and the Station's log does not say it is one.
        self.shared.ended_reported.store(true, Ordering::Release);
        if let Some(session) = &self.session {
            session.close();
        }
        Ok(())
    }
}

/// A user message in stream-json's shape: its text, after the images a message in AI6's
/// content form carries, each as a base64 `image` block.
/// A user message as the driver writes it, for the tests that hold its shape.
#[cfg(test)]
pub(super) fn user_input(text: &str) -> Value {
    let blocks = coqui_acp_claude::user_blocks(&contents(text)).unwrap();
    json!({"type": "user", "message": {"role": "user", "content": blocks}})
}

pub(super) fn event(kind: &str, text: Option<String>) -> AgentEvent {
    AgentEvent {
        kind: kind.to_string(),
        text,
        data: None,
        limit: None,
        tools: Vec::new(),
        report: None,
    }
}

/// Recognises Claude Code's refusal to continue until a quota resets: the driver's reading of the line
/// ([`coqui_acp_claude::limit_of_line`]), with the wait the words state and the one limit that follows the
/// work and not the account.
fn stated_limit(mut limit: LimitHit) -> (LimitHit, Option<String>) {
    let text = limit.text.clone();
    // A wait the words state (`retry after 90 seconds`) is the refusal's own.
    limit.retry_after = text
        .as_deref()
        .and_then(|words| {
            infer_limit(
                words,
                &["429", "usage limit", "limit reached", "hit your limit"],
            )
        })
        .and_then(|stated| stated.retry_after);
    (limit, text)
}

#[cfg(test)]
pub(super) fn decode_limit(value: &Value) -> Option<(LimitHit, Option<String>)> {
    coqui_acp_claude::limit_of_line(value).map(stated_limit)
}

/// The quota a `rate_limit_event` reports, whatever its status: the window
/// (`rateLimitType`), the status, `resetsAt`, and `utilization` as thousandths when it is a
/// fraction between 0 and 1.
pub(super) fn decode_quota(line: &StreamLine) -> Vec<Bucket> {
    if line.kind_text() != Some("rate_limit_event") {
        return Vec::new();
    }
    let Some(info) = line.rate_limit() else {
        return Vec::new();
    };
    let mut bucket = Bucket::new(info.window.text().unwrap_or("unknown"));
    if let Some(used) = info
        .utilization
        .copied()
        .filter(|fraction| (0.0..=1.0).contains(fraction))
    {
        bucket.limit = Some(1000);
        bucket.used = Some((used * 1000.0).round() as u64);
    }
    bucket.refill = Refill::FixedWindow {
        length: None,
        resets_at: info.resets_at.copied().map(unix_seconds),
    };
    bucket.status = match info.status.text() {
        Some("allowed") => BucketStatus::Ok,
        Some("allowed_warning") => BucketStatus::Warning,
        Some("rejected") => BucketStatus::Exhausted,
        _ => BucketStatus::Unknown,
    };
    vec![bucket]
}

/// A Unix timestamp that may be in seconds or milliseconds.
fn unix_seconds(value: i64) -> i64 {
    if value > 100_000_000_000 {
        value / 1000
    } else {
        value
    }
}

fn decode_event(
    line: &StreamLine,
    bytes: Vec<u8>,
    limit: impl FnOnce() -> Option<LimitHit>,
    refusal: impl FnOnce() -> Option<String>,
) -> Option<AgentEvent> {
    let event_type = line.kind_text().unwrap_or("event");
    if event_type == "user" {
        return None;
    }
    if let Some((limit, text)) = limit().map(stated_limit) {
        return Some(AgentEvent {
            kind: LIMIT_EVENT.to_owned(),
            text,
            data: Some(bytes),
            limit: Some(limit),
            tools: Vec::new(),
            report: decode_report(line),
        });
    }
    // Claude Code retries a gateway's refusal for hours (`api_retry`); a token-cap refusal is the
    // same every time, so the turn ends with the gateway's own words.
    if event_type == "system"
        && line.subtype.text() == Some("api_retry")
        && let Some(words) = refusal()
    {
        return Some(AgentEvent {
            data: Some(bytes),
            ..event("failed", Some(words))
        });
    }
    let tools = decode_tools(line);
    let error_result = event_type == "result" && result_is_error(line);
    let kind = match event_type {
        "result" if error_result => "failed",
        "result" => "completed",
        "error" => "failed",
        "assistant" if !tools.is_empty() => "tool",
        "assistant" | "stream_event" => "text",
        other => other,
    };
    let text = line
        .text()
        .map(str::to_string)
        .or_else(|| error_result.then(|| result_errors(line)).flatten());
    Some(AgentEvent {
        kind: kind.to_string(),
        text,
        data: Some(bytes),
        limit: None,
        tools,
        report: decode_report(line),
    })
}

/// [`decode_event`] of a line that is read here.
#[cfg(test)]
pub(super) fn decoded(value: &Value, bytes: Vec<u8>) -> Option<AgentEvent> {
    decode_event(
        &read_line(value),
        bytes,
        || coqui_acp_claude::limit_of_line(value),
        || ai6::TokenCapRefusal::deserialize(value).ok()?.into_text(),
    )
}

/// What a line holds of the members this handler reads; a line that is no object holds none.
#[cfg(test)]
pub(super) fn read_line(value: &Value) -> StreamLine {
    if value.is_object() {
        StreamLine::deserialize(value).unwrap_or_default()
    } else {
        StreamLine::default()
    }
}

/// The event for the calls a `result` lists under `permission_denials`, a turn that otherwise
/// reads as a success: its text names each tool once, in the order first refused, and its data
/// lists every call as `{"tool", "target"}`, the target being the one field of the call's input
/// that says what it reached (a path, a command, an address or a pattern). The rest of the input
/// stays out, since it may hold anything the model wrote; the reader cuts and screens the target.
pub(super) fn decode_denials(line: &StreamLine) -> Option<AgentEvent> {
    if line.kind_text() != Some("result") {
        return None;
    }
    let calls = line.denied_calls()?;
    let mut tools: Vec<&str> = Vec::new();
    for call in &calls {
        if !tools.contains(&call.tool) {
            tools.push(call.tool);
        }
    }
    let mut denied = (!tools.is_empty()).then(|| event(DENIED_EVENT, Some(tools.join(", "))))?;
    denied.data = serde_json::to_vec(&calls).ok();
    Some(denied)
}

/// Whether a `result` reports that the turn did not do its work: `is_error`, which Claude Code
/// 2.1.316 sets with `subtype: success` when no login reached a model, or an `error_*` subtype.
fn result_is_error(line: &StreamLine) -> bool {
    line.is_error.copied() == Some(true)
        || line
            .subtype
            .text()
            .is_some_and(|subtype| subtype.starts_with("error"))
}

/// The `errors` of a `result` with no `result` text, one per line.
fn result_errors(line: &StreamLine) -> Option<String> {
    let errors = line.error_texts();
    (!errors.is_empty()).then(|| errors.join("\n"))
}

/// The tools an `assistant` message calls, one per tool-call content block: a `tool_use`
/// block (a tool Claude Code runs) by its `name`; any other `*_tool_use` block, which the
/// Messages API runs itself (`server_tool_use` for the advisor, web search or code execution,
/// `mcp_tool_use` for its MCP connector), as `TYPE:NAME`, which no `mcp__` rule matches.
pub(super) fn decode_tools(line: &StreamLine) -> Vec<String> {
    if line.kind_text() != Some("assistant") {
        return Vec::new();
    }
    line.block_kinds()
        .into_iter()
        .filter_map(|(kind, name)| {
            let kind = kind?;
            let name = name.unwrap_or("");
            match kind {
                "tool_use" => Some(name.to_owned()),
                kind if kind.ends_with("_tool_use") => Some(format!("{kind}:{name}")),
                _ => None,
            }
        })
        .collect()
}

/// The content block types an `assistant` message of a restricted Run may hold: prose,
/// reasoning, and a call of a tool Claude Code runs (checked by name).
const EXPECTED_BLOCKS: [&str; 4] = ["text", "thinking", "redacted_thinking", "tool_use"];

/// Every content block of an `assistant` message whose type is not [`EXPECTED_BLOCKS`], as
/// `TYPE` or `TYPE:NAME`: a call the Messages API runs itself (`server_tool_use`,
/// `mcp_tool_use`), its result (`web_search_tool_result`, `mcp_tool_result`), a block with no
/// type, or one of a type Claude Code adds later.
pub(super) fn unexpected_blocks(line: &StreamLine) -> Vec<String> {
    if line.kind_text() != Some("assistant") {
        return Vec::new();
    }
    line.block_kinds()
        .into_iter()
        .filter_map(|(kind, name)| {
            let kind = kind.unwrap_or("");
            if EXPECTED_BLOCKS.contains(&kind) {
                return None;
            }
            let kind = if kind.is_empty() { "untyped" } else { kind };
            Some(match name {
                Some(name) => format!("{kind}:{name}"),
                None => kind.to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod steering_tests {
    use super::*;

    /// A `user` line as Claude Code 2.1.358 writes a message back, taking it between two steps.
    const REPLAY: &str = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Reply TWO."}]},"parent_tool_use_id":null,"uuid":"8e8a6cda-08d8-47a2-aad6-6be01a7d8fff","isReplay":true}"#;

    fn running() -> Shared {
        let shared = Shared::new(None, None, Arc::new(Link::default()));
        shared.begins();
        shared
            .steering
            .lock()
            .unwrap()
            .waiting
            .push(("1".to_owned(), "Reply TWO.".to_owned()));
        shared
    }

    fn replay(shared: &Shared) {
        let value: Value = serde_json::from_str(REPLAY).unwrap();
        assert!(shared.line(&read_line(&value), || None, || None));
    }

    fn kinds(shared: &Shared) -> Vec<(String, Option<String>)> {
        shared
            .events
            .lock()
            .unwrap()
            .drain(..)
            .map(|event| (event.kind, event.text))
            .collect()
    }

    fn end() -> TurnEnd {
        TurnEnd::Stopped {
            stop: Stop::EndTurn,
            result: None,
        }
    }

    #[test]
    fn words_taken_between_two_steps_end_with_the_one_result() {
        let shared = running();
        replay(&shared);
        assert_eq!(
            kinds(&shared),
            [(ai6::TAKEN_EVENT.to_owned(), Some("1".to_owned()))]
        );
        assert!(!shared.goes_on(&end()));
    }

    #[test]
    fn words_still_waiting_at_a_result_hold_the_turn_over_for_the_next() {
        let shared = running();
        assert!(shared.goes_on(&end()));
        replay(&shared);
        assert!(!shared.goes_on(&end()));

        // One that is never written back ends the turn at the second result.
        let shared = running();
        assert!(shared.goes_on(&end()));
        assert!(!shared.goes_on(&end()));
    }

    #[test]
    fn a_stopped_turn_waits_for_nothing() {
        let shared = running();
        assert!(!shared.goes_on(&TurnEnd::stopped(Stop::Cancelled)));
    }
}
