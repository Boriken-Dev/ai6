//! The Run ledger: what each Mission's Runs were asked and answered, kept in the Registry
//! while they run, in the standard history format (`coqui-acp-history`).
//!
//! The Station is the client of every Run, so the prompts it sends and the events it reads are
//! the whole conversation. A [`MissionLedger`] turns them into history lines in the order they
//! happen, replaces the values of the secrets the Station issued to the Run when
//! `[ledger] redact_issued_secrets` is on, and writes them to the Registry in batches
//! (`[ledger] batch_lines`, `batch_wait`), so a Station killed mid-turn leaves the ledger up to
//! its last batch. One ledger serves a Mission across its Runs: a line's `_meta` names its Run.
//!
//! The pieces an answer streams in are one line: they are held up to `[ledger] join_wait` or
//! `join_bytes`, and whatever else the Run does writes them first. Only what is stored is joined;
//! a person attached to the Run is sent each piece as it arrives.
//!
//! What a ledger holds of a tool call is what the handler's event says: the tool's name, not
//! its input. A handler's own record (the Run context) keeps the rest.

use crate::TimelineDetailKey;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use crate::directorates::section_00::turn_facts::TURN_FACTS_EVENT;
use coqui_acp_history::conversation::{derived_uuid, is_uuid};
use coqui_acp_history::{
    Body, Header, Line, Origin, RedactionSettings, Redactor, Stop, StopReason, Trigger,
};
use coqui_acp_provider::{
    AgentEvent, CANCELLED_EVENT, COMPLETED_EVENT, FAILED_EVENT, LIMIT_EVENT, TEXT_EVENT, TOOL_EVENT,
};
use serde::Serialize;

use super::{DaemonState, unix_now};
use crate::directorates::q::outbound::cut_before_secret;
use crate::directorates::registry::ledgers::{LedgerWrite, RunLedgerStore, standing_ledger};
use crate::directorates::registry::timeline::TimelineEvent;
use crate::directorates::section_00::agent::StartLedger;
use crate::directorates::section_00::session_command::{COMPACTED_EVENT, SessionChange};
use crate::directorates::section_00::turn_facts::TurnFacts;
use crate::station::limits::{CompactionMode, LedgerSettings};

/// The `_meta` key of a line that names the Run it belongs to.
#[cfg(test)]
pub(super) const RUN_META: &str = "dev.coqui.ai6/run";

/// The `_meta` key of the line that ends a turn, which holds what the harness said of the turn: a turn record whose
/// tags are the harness's facts (`acp:claude:subagents`, ...).
#[cfg(test)]
pub(super) const TURN_META: &str = "dev.coqui.ai6/turn";

/// A history line's `_meta` as this ledger writes it.
#[derive(Serialize)]
struct LineMeta<'a> {
    /// The Run the line belongs to.
    #[serde(rename = "dev.coqui.ai6/run", skip_serializing_if = "Option::is_none")]
    run: Option<&'a str>,
    /// On a prompt a person typed, their ID; absent on one of the Station's own.
    #[serde(rename = "dev.coqui.ai6/from", skip_serializing_if = "Option::is_none")]
    from: Option<&'a str>,
    /// On the line that ends a turn, what the harness said of it, as a turn record.
    #[serde(rename = "dev.coqui.ai6/turn", skip_serializing_if = "Option::is_none")]
    turn: Option<&'a coqui_acp_history::TurnRecord>,
}

impl<'a> LineMeta<'a> {
    /// The `_meta` of a line that says only its Run.
    fn of(run: Option<&'a str>) -> Self {
        Self {
            run,
            from: None,
            turn: None,
        }
    }
}

/// The harness name a Station's ledger header carries.
const ORIGIN: &str = "ai6";

/// Whether an event of this kind only counts, or says the Agent is busy: text after it goes on with
/// the message before it.
pub(super) fn leaves_the_answer_open(kind: &str) -> bool {
    matches!(kind, TURN_FACTS_EVENT | "usage" | "model-usage" | "working")
}

/// The time as RFC 3339 in whole seconds, UTC.
fn stamp(at: f64) -> String {
    time::OffsetDateTime::from_unix_timestamp(at.max(0.0) as i64)
        .ok()
        .and_then(|time| {
            time.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned())
}

/// One Mission's ledger as the Station builds it.
pub(super) struct MissionLedger {
    mission: String,
    operation: String,
    header: Header,
    pending: Vec<String>,
    /// Lines dropped, the oldest first, while the Registry refused them, that no written line
    /// tells of yet.
    dropped: usize,
    /// Whether the last write that ended was refused: only then are the lines held to
    /// `[ledger] held_lines`.
    refused: bool,
    oldest: Option<Instant>,
    /// Whether a turn is open: a prompt was written and no turn end after it.
    open: bool,
    calls: u64,
    /// The values the redactor replaces.
    secrets: Vec<String>,
    redactor: Option<Redactor>,
    lines_seen: u64,
    line_bytes: Option<usize>,
    settings: LedgerSettings,
    /// A ledger already in the Registry that is not a history the format reads: nothing is
    /// added to it.
    broken: bool,
    redactions: Option<u64>,
    /// What the harness said of the turn that is open, for the line that ends it.
    facts: Option<TurnFacts>,
    /// Its Run ended and none has written into it since: it is let go of once its lines are written.
    ended: bool,
    /// The agent's text that is not yet a line.
    said: Option<Said>,
    /// A line reached `[ledger] join_bytes`, so what is pending is written now.
    full: bool,
}

/// Pieces of one Run's answer on their way to being one line.
struct Said {
    run: Option<String>,
    text: String,
    /// The bytes `text` takes inside a line, escaped.
    escaped: usize,
    /// When the first piece was said, which is the line's time.
    at: f64,
    /// When the Station took it.
    since: Instant,
}

/// The bytes `text` takes as a JSON string's content.
fn escaped_len(text: &str) -> usize {
    serde_json::to_string(text).map_or(text.len(), |quoted| quoted.len() - 2)
}

/// What one write carries, taken out of its ledger so that the Registry is written without the
/// ledger's lock.
struct Batch {
    mission: String,
    operation: String,
    header: String,
    lines: Vec<String>,
    /// How many dropped lines the first of `lines` tells of; 0 when it is a line as any other.
    dropped: usize,
    oldest: Option<Instant>,
    redactions: Option<u64>,
}

impl Batch {
    fn send(&self, store: &dyn RunLedgerStore, at: f64) -> std::io::Result<()> {
        store.append_run_ledger(&LedgerWrite::new(
            &self.mission,
            &self.operation,
            &self.header,
            &self.lines,
            at,
        ))
    }
}

impl MissionLedger {
    /// A ledger for `mission` of `operation`, continuing the one `store` holds when it holds
    /// one. `secrets` are the values to replace when `settings` ask for it.
    pub(super) fn open(
        store: &dyn RunLedgerStore,
        mission: &str,
        operation: &str,
        secrets: Vec<String>,
        settings: &LedgerSettings,
        line_bytes: crate::bounds::Limit,
    ) -> Self {
        let mut ledger = Self {
            mission: mission.to_owned(),
            operation: operation.to_owned(),
            header: Header::new(
                if is_uuid(mission) {
                    mission.to_ascii_lowercase()
                } else {
                    derived_uuid(mission, "ai6-ledger", 0)
                },
                Origin::new(ORIGIN),
            ),
            pending: Vec::new(),
            dropped: 0,
            refused: false,
            oldest: None,
            open: false,
            calls: 0,
            secrets: Vec::new(),
            redactor: None,
            lines_seen: 0,
            line_bytes: line_bytes
                .get()
                .and_then(|bytes| usize::try_from(bytes).ok()),
            settings: settings.clone(),
            broken: false,
            redactions: None,
            facts: None,
            ended: false,
            said: None,
            full: false,
        };
        ledger.header.created_at = Some(stamp(unix_now()));
        match store.run_ledger(mission) {
            Ok(Some(held)) => match held.document() {
                Ok(document) => {
                    ledger.open = document.check().is_ok_and(|summary| summary.open_turn);
                    ledger.calls = held.cut + held.lines.len() as u64;
                    ledger.header = document.header;
                }
                Err(error) => {
                    tracing::error!(
                        "Mission {mission}: its Run ledger is not a history ({error}), so \
                         nothing more is added to it"
                    );
                    ledger.broken = true;
                }
            },
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "Mission {mission}: its Run ledger could not be read");
                ledger.broken = true;
            }
        }
        ledger.secrets = secrets;
        ledger.rebuild_redactor();
        ledger.redactions = ledger.replaced();
        ledger
    }

    fn rebuild_redactor(&mut self) {
        if !self.settings.redact_issued_secrets {
            return;
        }
        let mut redaction = RedactionSettings::default();
        redaction.values.clone_from(&self.secrets);
        match Redactor::try_new(&redaction) {
            Ok(redactor) => self.redactor = Some(redactor),
            Err(error) => {
                tracing::error!(
                    "Mission {}: its ledger redaction is off: {error}",
                    self.mission
                );
            }
        }
    }

    /// Also replaces `values`: what a Run writing into the ledger was issued.
    pub(super) fn add_secrets<'v>(&mut self, values: impl IntoIterator<Item = &'v str>) {
        let before = self.secrets.len();
        for value in values {
            if !self.secrets.iter().any(|held| held == value) {
                self.secrets.push(value.to_owned());
            }
        }
        if self.secrets.len() != before {
            self.rebuild_redactor();
        }
    }

    /// A prompt sent to the Run `run`.
    pub(super) fn prompt(&mut self, run: Option<&str>, text: &str, at: f64) {
        self.prompt_of(run, None, text, at);
    }

    /// A prompt sent to the Run `run`, typed by the person `from` when one did.
    fn prompt_of(&mut self, run: Option<&str>, from: Option<&str>, text: &str, at: f64) {
        // What a harness said after its turn ended is no fact of the turn this prompt starts.
        self.facts = None;
        if self.open {
            self.push(run, Line::turn_end(Stop::Acp(StopReason::Cancelled)), at);
        }
        self.write_said();
        self.write_line(
            LineMeta {
                run,
                from,
                turn: None,
            },
            Line::text_prompt(text),
            at,
        );
    }

    /// Words of the person `from` that reached the turn under way. They are an update of it, as a
    /// prompt would open another.
    fn said_by(&mut self, from: &str, text: &str, at: f64) {
        self.write_said();
        self.write_line(
            LineMeta {
                run: None,
                from: Some(from),
                turn: None,
            },
            update_line(&MessageChunk {
                session_update: "user_message_chunk",
                content: TextContent { kind: "text", text },
            }),
            at,
        );
    }

    /// An event the Run `run` reported.
    pub(super) fn event(&mut self, run: Option<&str>, event: &AgentEvent, at: f64) {
        // Anything the Run does ends the text before it, but what only counts or says it is busy.
        if event.kind != TEXT_EVENT && !leaves_the_answer_open(&event.kind) {
            self.write_said();
        }
        match event.kind.as_str() {
            TEXT_EVENT => {
                if let Some(text) = event.text.as_deref().filter(|text| !text.is_empty()) {
                    self.say(run, text, at);
                }
            }
            TOOL_EVENT => {
                self.calls += 1;
                let title = if event.tools.is_empty() {
                    event.text.clone().unwrap_or_else(|| "tool".to_owned())
                } else {
                    event.tools.join(", ")
                };
                self.push(
                    run,
                    update_line(&ToolCall {
                        session_update: "tool_call",
                        tool_call_id: format!("ai6-call-{}", self.calls),
                        title: &title,
                        kind: "other",
                        status: "completed",
                    }),
                    at,
                );
            }
            COMPLETED_EVENT => self.end(run, Stop::Acp(StopReason::EndTurn), None, at),
            CANCELLED_EVENT => self.end(run, Stop::Acp(StopReason::Cancelled), None, at),
            FAILED_EVENT => self.end(run, Stop::Error, event.text.clone(), at),
            LIMIT_EVENT => self.end(
                run,
                Stop::Error,
                Some(
                    event
                        .text
                        .clone()
                        .unwrap_or_else(|| "a limit was reached".to_owned()),
                ),
                at,
            ),
            TURN_FACTS_EVENT => {
                // Each report holds all the harness knows of the turn so far: the last one stands.
                if let Some(facts) = TurnFacts::of(event) {
                    self.facts = Some(
                        facts.bounded(self.settings.subagents, self.settings.subagent_text_bytes),
                    );
                }
            }
            COMPACTED_EVENT => {
                let change = SessionChange::of(event);
                let trigger = change
                    .as_ref()
                    .and_then(|change| change.trigger.as_deref())
                    .and_then(|trigger| match trigger {
                        "auto" => Some(Trigger::Auto),
                        "manual" => Some(Trigger::Manual),
                        _ => None,
                    });
                self.push(
                    run,
                    Line::new(Body::Compaction {
                        summary: event.text.clone().filter(|text| !text.is_empty()),
                        trigger,
                        pre_tokens: change.and_then(|change| change.tokens_before),
                    }),
                    at,
                );
            }
            _ => {}
        }
    }

    /// Holds `text` of the agent's for more of the same Run to join it.
    fn say(&mut self, run: Option<&str>, text: &str, at: f64) {
        let escaped = escaped_len(text);
        // Half a line's bound, which leaves the rest for its envelope and what redaction adds.
        let room = self.line_bytes.map_or(usize::MAX, |bytes| bytes / 2);
        if self
            .said
            .as_ref()
            .is_some_and(|said| said.run.as_deref() != run)
        {
            self.write_said();
        } else if self
            .said
            .as_ref()
            .is_some_and(|said| said.escaped.saturating_add(escaped) > room)
        {
            self.release();
        }
        let said = self.said.get_or_insert_with(|| Said {
            run: run.map(str::to_owned),
            text: String::new(),
            escaped: 0,
            at,
            since: Instant::now(),
        });
        said.text.push_str(text);
        said.escaped += escaped;
        let most = self.settings.join_bytes.or_max();
        if said.text.len() >= most || said.escaped >= room {
            self.release();
            // At 0 nothing is joined, and the line waits for its batch as any other.
            self.full = most > 0;
        }
    }

    /// Queues the held text as a line while the answer goes on: all of it but an end that could
    /// begin a secret, which is read with what follows it.
    fn release(&mut self) {
        let Some(mut said) = self.said.take() else {
            return;
        };
        let cut = if self.redactor.is_some() {
            cut_before_secret(&said.text, self.secrets.iter().map(String::as_str))
        } else {
            said.text.len()
        };
        let rest = said.text.split_off(cut);
        if !said.text.is_empty() {
            let meta = LineMeta::of(said.run.as_deref());
            self.write_line(meta, message_chunk(&said.text), said.at);
            self.waited_since(said.since);
        }
        if !rest.is_empty() {
            said.escaped = escaped_len(&rest);
            said.text = rest;
            said.since = Instant::now();
            self.said = Some(said);
        }
    }

    /// Queues all of the held text: nothing of the agent's follows it in this line.
    fn write_said(&mut self) {
        if let Some(said) = self.said.take() {
            let meta = LineMeta::of(said.run.as_deref());
            self.write_line(meta, message_chunk(&said.text), said.at);
            self.waited_since(said.since);
        }
    }

    /// What was just queued waits for the batch from when it was said, not from now.
    fn waited_since(&mut self, since: Instant) {
        self.oldest = self.oldest.map(|oldest| oldest.min(since));
    }

    /// Whether the held text has waited `[ledger] join_wait`.
    fn said_long_enough(&self) -> bool {
        self.said
            .as_ref()
            .is_some_and(|said| said.since.elapsed() >= self.settings.join_wait.0)
    }

    fn end(&mut self, run: Option<&str>, stop: Stop, error: Option<String>, at: f64) {
        self.write_said();
        let facts = self.facts.take();
        if self.open {
            let record = facts
                .filter(|facts| !facts.is_empty())
                .map(|facts| facts.record(at as i64));
            self.push_with(
                run,
                Line::new(Body::TurnEnd { stop, error }),
                record.as_ref(),
                at,
            );
        }
    }

    /// Redacts, bounds and queues `line`; a line the redaction or the bound refuses is
    /// replaced by one of its kind that says so, so the turns keep their order.
    fn push(&mut self, run: Option<&str>, line: Line, at: f64) {
        self.push_with(run, line, None, at);
    }

    /// [`MissionLedger::push`] of a line whose `_meta` also holds what the harness said of the turn it ends.
    fn push_with(
        &mut self,
        run: Option<&str>,
        line: Line,
        turn: Option<&coqui_acp_history::TurnRecord>,
        at: f64,
    ) {
        self.write_said();
        self.write_line(
            LineMeta {
                turn,
                ..LineMeta::of(run)
            },
            line,
            at,
        );
    }

    /// [`MissionLedger::push_with`], leaving the held text where it is.
    fn write_line(&mut self, meta: LineMeta<'_>, mut line: Line, at: f64) {
        if self.broken {
            return;
        }
        line.at = Some(stamp(at));
        if meta.run.is_some() || meta.from.is_some() || meta.turn.is_some() {
            line.meta = serde_json::to_value(meta).ok();
        }
        self.lines_seen += 1;
        if let Some(redactor) = &mut self.redactor
            && redactor.line(self.lines_seen, &mut line).is_err()
        {
            line = withheld(&line, "redaction refused it");
        }
        let mut text = line.to_json();
        let too_long =
            |text: &str, bound: Option<usize>| bound.is_some_and(|bound| text.len() > bound);
        if text
            .as_ref()
            .is_ok_and(|text| too_long(text, self.line_bytes))
        {
            let size = text.as_ref().map_or(0, String::len);
            line = withheld(
                &line,
                &format!("a line of {size} bytes left out, past its bound"),
            );
            text = line.to_json();
        }
        let Ok(text) = text else {
            line = withheld(&line, "the format refused it");
            let Ok(text) = line.to_json() else {
                return;
            };
            self.queue(&line, text);
            return;
        };
        self.queue(&line, text);
    }

    fn queue(&mut self, line: &Line, text: String) {
        match &line.body {
            Body::Prompt { .. } => self.open = true,
            Body::TurnEnd { .. } => self.open = false,
            _ => {}
        }
        self.pending.push(text);
        self.drop_past_the_bound();
        self.oldest.get_or_insert_with(Instant::now);
    }

    /// Drops the oldest lines past `[ledger] held_lines` and counts them, when the Registry does not
    /// take them. A write that hangs ends refused at the Registry's own timeout.
    fn drop_past_the_bound(&mut self) {
        if !self.refused {
            return;
        }
        let most = self.settings.held_lines.or_max();
        let over = self.pending.len().saturating_sub(most);
        self.pending.drain(..over);
        self.dropped += over;
    }

    /// Whether a write is due: the batch is full or its oldest line has waited the batch wait, or
    /// the held text has waited or grown enough.
    pub(super) fn due(&self) -> bool {
        self.full
            || self.said_long_enough()
            || self.pending.len() >= self.settings.batch_lines.max(1) as usize
            || self
                .oldest
                .is_some_and(|since| since.elapsed() >= self.settings.batch_wait.0)
    }

    /// Takes out what is to be written: the pending lines and the header as it stands. `None`
    /// when there is nothing new.
    fn take(&mut self) -> Option<Batch> {
        if self.said_long_enough() {
            self.release();
        }
        self.full = false;
        if self.pending.is_empty() && self.redactions == self.replaced() {
            return None;
        }
        if let (Some(redactor), true) = (&self.redactor, self.replaced().is_some_and(|n| n > 0)) {
            self.header.redacted = Some(redactor.mark());
        }
        let Ok(header) = self.header.to_line() else {
            tracing::info!("Mission {}: its ledger header is not valid", self.mission);
            return None;
        };
        let mut lines = std::mem::take(&mut self.pending);
        let mut dropped = 0;
        if self.dropped > 0 {
            let mut note = message_chunk(&format!(
                "[left out of the ledger: {} lines the Registry did not take in time]",
                self.dropped
            ));
            note.at = Some(stamp(unix_now()));
            if let Ok(note) = note.to_json() {
                lines.insert(0, note);
                dropped = std::mem::take(&mut self.dropped);
            }
        }
        Some(Batch {
            mission: self.mission.clone(),
            operation: self.operation.clone(),
            header,
            lines,
            dropped,
            oldest: self.oldest.take(),
            redactions: self.replaced(),
        })
    }

    /// Records how the write of `batch` went. A refused batch goes back before what was queued
    /// since, so the order holds, and is kept for the next write.
    fn settle(&mut self, batch: Batch, written: std::io::Result<()>) {
        match written {
            Ok(()) => {
                self.redactions = batch.redactions;
                self.refused = false;
            }
            Err(error) => {
                tracing::error!(
                    "Mission {}: its Run ledger was not written: {error}",
                    self.mission
                );
                let newer = std::mem::replace(&mut self.pending, batch.lines);
                self.pending.extend(newer);
                if batch.dropped > 0 {
                    // The next write tells of these and of what is dropped until then.
                    self.pending.remove(0);
                    self.dropped += batch.dropped;
                }
                self.refused = true;
                self.drop_past_the_bound();
                self.oldest = batch.oldest.or(self.oldest);
            }
        }
    }

    /// One write of a ledger no other thread holds.
    #[cfg(test)]
    pub(super) fn write(&mut self, store: &dyn RunLedgerStore, at: f64) {
        self.release();
        if let Some(batch) = self.take() {
            let written = batch.send(store, at);
            self.settle(batch, written);
        }
    }

    fn replaced(&self) -> Option<u64> {
        self.redactor
            .as_ref()
            .map(|redactor| redactor.report().replaced)
    }
}

/// An ACP `agent_message_chunk` update of plain text.
#[derive(Serialize)]
struct MessageChunk<'a> {
    #[serde(rename = "sessionUpdate")]
    session_update: &'static str,
    content: TextContent<'a>,
}

/// A text content block.
#[derive(Serialize)]
struct TextContent<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
}

/// An ACP `tool_call` update: the tool's name and that it completed, nothing of its input.
#[derive(Serialize)]
struct ToolCall<'a> {
    #[serde(rename = "sessionUpdate")]
    session_update: &'static str,
    #[serde(rename = "toolCallId")]
    tool_call_id: String,
    title: &'a str,
    kind: &'static str,
    status: &'static str,
}

/// The history line of an ACP session update.
fn update_line(update: &impl Serialize) -> Line {
    Line::update(serde_json::to_value(update).unwrap_or_default())
}

/// The line of `text` the agent said.
fn message_chunk(text: &str) -> Line {
    update_line(&MessageChunk {
        session_update: "agent_message_chunk",
        content: TextContent { kind: "text", text },
    })
}

/// A line of the kind of `line` that says why it holds nothing of what it was.
fn withheld(line: &Line, why: &str) -> Line {
    let note = format!("[left out of the ledger: {why}]");
    let mut replacement = match &line.body {
        Body::Prompt { .. } => Line::text_prompt(&note),
        Body::TurnEnd { stop, .. } => Line::new(Body::TurnEnd {
            stop: *stop,
            error: None,
        }),
        Body::Compaction { .. } => Line::new(Body::Compaction {
            summary: None,
            trigger: None,
            pre_tokens: None,
        }),
        _ => message_chunk(&note),
    };
    replacement.at.clone_from(&line.at);
    replacement.meta = line.meta.clone();
    replacement
}

/// What a Run that continues a Mission starts from, as far as the Mission's ledger gives it.
#[derive(Default)]
pub(super) struct NewRun {
    /// Pieces of initial context: the history replayed and quoted with a note of what did not
    /// carry, for a handler that cannot resume from a transcript.
    pub(super) context: Vec<String>,
    /// The ledger for the handler to write its harness's transcript from and resume.
    pub(super) ledger: Option<StartLedger>,
    /// The tokens the seeded history held and the budget it was fitted to, when the Run is to be
    /// asked to compact as its first turn.
    pub(super) compact: Option<(u64, u64)>,
}

/// Where a Run's harness runs and keeps its transcripts, as far as what its handler may write
/// for it depends on that.
#[derive(Clone, Copy, Debug)]
pub(super) struct Placement {
    /// The harness runs on a Theater away from its handler, under the Station's detached
    /// wrapper.
    pub(super) wrapped: bool,
    /// The Run works through the Station's Theater tools (remote-hands mode): Codex then hands
    /// its commands to the Theater only as a thread starts, so a thread that starts from a
    /// transcript would run them on the Station.
    pub(super) remote_hands: bool,
    /// Whether the home the harness reads its transcripts from may take a new one: it is the
    /// Run's own, or the account of the Runs before it, never another person's persistent login
    /// directory (`accounts::takes_transcript`).
    pub(super) own_home: bool,
}

impl Placement {
    /// Whether the harness runs on the host its handler runs on, as a plain local Run in a home
    /// that may take a transcript, so the handler can write the transcript where the harness
    /// resumes from it.
    fn beside_handler(self) -> bool {
        !self.wrapped && !self.remote_hands && self.own_home
    }
}

/// What a Run of `handler` that continues Mission `mission` of `operation` is given of the
/// Mission's ledger. `placement` says whether the handler may write the transcript where the
/// harness resumes from it; `can_compact` is whether the handler carries out a compaction
/// command. Nothing when the Station keeps no ledger, `[ledger] seed_new_runs` is off, the
/// ledger is empty, belongs to another Operation, or the handler cannot start from one; what it
/// did is put on the Operation's timeline.
pub(super) fn new_run_start(
    state: &DaemonState,
    operation: Option<&str>,
    mission: &str,
    handler: &str,
    (placement, can_compact): (Placement, bool),
) -> NewRun {
    let limits = state.station.limits();
    let settings = limits.ledger.clone();
    if !settings.keep || !settings.seed_new_runs {
        return NewRun::default();
    }
    // The Run this one replaces may still be closing here: a limit queues the Mission again
    // before its event pump has written the last batch.
    state.ledgers.flush(state, mission, true);
    let ledger = match state.intake.run_ledger(mission) {
        Ok(Some(ledger)) if !ledger.lines.is_empty() => ledger,
        Ok(_) => return NewRun::default(),
        Err(error) => {
            tracing::warn!(%error, "Mission {mission}: its Run ledger could not be read");
            return NewRun::default();
        }
    };
    // A ledger is read only by the Operation it belongs to.
    if operation != Some(ledger.operation.as_str()) {
        tracing::info!(
            "Mission {mission}: its Run ledger belongs to another Operation, so it is not used"
        );
        return NewRun::default();
    }
    let budget = Budget {
        window: settings.seed_bytes.get(),
        // Where the Station starts every conversation fresh it does not ask to compact either.
        compact: settings.compact_first
            && can_compact
            && limits.harness.compaction != CompactionMode::Fresh,
        bytes_per_token: u64::from(settings.bytes_per_token),
    };
    let (start, said) = seed_of(&ledger, handler, budget, placement);
    if let Some(operation) = operation {
        let event = TimelineEvent::new("ledger", "seeded", operation, state.clock.now() as f64)
            .mission(mission)
            .detail(TimelineDetailKey::Detail, said);
        let _ = state.intake.record_event(&event);
    }
    start
}

/// How much of a ledger a new Run is given and what it is asked to do with it.
#[derive(Clone, Copy, Debug)]
struct Budget {
    /// Bytes of context the model's window leaves for the history; `None` takes all of it.
    window: Option<u64>,
    /// Whether a Run that got only part of the history is asked to compact first.
    compact: bool,
    /// Bytes of ledger text counted as one token (`[ledger] bytes_per_token`).
    bytes_per_token: u64,
}

/// What a ledger gives a new Run of `handler`, and a sentence for the timeline.
fn seed_of(
    ledger: &crate::directorates::registry::ledgers::RunLedger,
    handler: &str,
    budget: Budget,
    placement: Placement,
) -> (NewRun, String) {
    use crate::directorates::section_00::ledger_seed::{
        ANTIGRAVITY, CLAUDE, CODEX, SeedRequest, Seeding, seed,
    };
    let unused = |why: String| (NewRun::default(), format!("the ledger was not used: {why}"));
    let document = match ledger.document() {
        Ok(document) => document,
        Err(error) => return unused(format!("the ledger is not a history: {error}")),
    };
    let session = derived_uuid(&ledger.mission, "ai6-seed", 0);
    // The harness's own transcript is the handler's to write, so only a handler whose harness
    // runs beside it takes the ledger itself; every other handler reads the quoted history.
    let target = match handler {
        ANTIGRAVITY => ANTIGRAVITY,
        CLAUDE | CODEX if placement.beside_handler() => handler,
        _ => "acp",
    };
    let window = budget.window;
    let seeded = match seed(
        &document,
        &SeedRequest::new(target, "/", &session).window(window),
    ) {
        Ok(seeded) => seeded,
        Err(error) => return unused(error),
    };
    let said = seeded.timeline_summary();
    match &seeded.seeding {
        Seeding::Transcript { .. } => {
            // Only what fits the window travels to the handler.
            let start = StartLedger::fitted(&document, window);
            let compacting = budget.compact && seeded.compact_first();
            let held: u64 = ledger.lines.iter().map(|line| line.len() as u64).sum();
            let per = budget.bytes_per_token.max(1);
            (
                NewRun {
                    context: seeded.transcript_note(compacting).into_iter().collect(),
                    // The handler names the session: each start writes a transcript of its own, and
                    // one already written is never replaced.
                    ledger: Some(start),
                    compact: compacting.then(|| (held / per, window.unwrap_or(held) / per)),
                },
                said,
            )
        }
        Seeding::Context { text } => (
            NewRun {
                context: vec![text.clone(), seeded.replay_note()],
                ..NewRun::default()
            },
            said,
        ),
        Seeding::Refused { reason } => unused(reason.clone()),
    }
}

/// A charge's standing Run, as the ledger book knows it. Only an Operation's charge keeps a
/// ledger: a Station's or M's has no Operation to own it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Standing {
    /// The ledger's key.
    pub(super) ledger: String,
    /// The Operation the charge serves, which owns the ledger.
    pub(super) operation: String,
    /// The key the Run's credentials were issued under, whose secrets the ledger replaces.
    credentials: String,
}

impl Standing {
    /// The charge Run issued credentials under `credentials`, of `operation` when it serves one.
    pub(super) fn of(credentials: &str, operation: Option<&str>) -> Option<Self> {
        Some(Self {
            ledger: standing_ledger(credentials),
            operation: operation
                .filter(|operation| !operation.is_empty())?
                .to_owned(),
            credentials: credentials.to_owned(),
        })
    }
}

/// Whose a ledger is, and with it what the Run a line is of was issued.
#[derive(Clone, Copy)]
enum Owner<'a> {
    /// A Mission of this Station, and its Run's environment; `None` is the Run the Station holds now.
    Mission(Option<&'a BTreeMap<String, String>>),
    /// A charge's standing Run.
    Standing(&'a Standing),
}

/// Every Mission's ledger this Station is writing. No lock of the book is held over a read or
/// a write of the Registry, so one ledger's wait is nobody else's.
#[derive(Default)]
pub(super) struct LedgerBook {
    missions: Mutex<HashMap<String, Arc<Slot>>>,
}

/// One ledger of the book. `writing` is taken before `held`, never while it.
#[derive(Default)]
struct Slot {
    /// Held while lines are queued or taken out, and while the ledger is first read.
    held: Mutex<Held>,
    /// Held over one write, so batches reach the Registry in the order they were taken.
    writing: Mutex<()>,
}

#[derive(Default)]
enum Held {
    #[default]
    Unopened,
    Open(Box<MissionLedger>),
    /// Let go of, and out of the book: whoever still has the slot asks the book again.
    Gone,
}

impl Slot {
    /// Writes what is pending when `when` says so, after any write of this ledger under way.
    fn write(&self, store: &dyn RunLedgerStore, when: impl FnOnce(&mut MissionLedger) -> bool) {
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        self.write_batch(store, when);
    }

    /// [`Slot::write`] for a caller that holds `writing`.
    fn write_batch(
        &self,
        store: &dyn RunLedgerStore,
        when: impl FnOnce(&mut MissionLedger) -> bool,
    ) {
        let batch = match self.held.lock() {
            Ok(mut held) => match &mut *held {
                Held::Open(ledger) => when(ledger).then(|| ledger.take()).flatten(),
                _ => None,
            },
            Err(_) => None,
        };
        let Some(batch) = batch else { return };
        let written = batch.send(store, unix_now());
        if let Ok(mut held) = self.held.lock()
            && let Held::Open(ledger) = &mut *held
        {
            ledger.settle(batch, written);
        }
    }
}

impl LedgerBook {
    fn slot(&self, key: &str) -> Option<Arc<Slot>> {
        self.missions.lock().ok()?.get(key).cloned()
    }

    /// Queues what `work` adds to the ledger `key`, opening it first, and writes the batch when
    /// it is due.
    fn record(
        &self,
        state: &DaemonState,
        store: &dyn RunLedgerStore,
        key: &str,
        owner: Owner<'_>,
        work: impl FnOnce(&mut MissionLedger),
    ) {
        let settings = state.station.limits().ledger.clone();
        if !settings.keep {
            return;
        }
        let min = state.station.limits().secrets.min_matched_bytes;
        let remembered: Vec<String> = match owner {
            Owner::Standing(standing) => {
                super::credentials::masked_values(state, &standing.credentials)
            }
            // A Run taken up again after a restart holds secrets its environment here does not.
            Owner::Mission(Some(environment)) => {
                let masked = super::credentials::masked_values(state, key);
                environment.values().cloned().chain(masked).collect()
            }
            Owner::Mission(None) => {
                let environment = state.runs.lock().ok().and_then(|runs| {
                    let run = runs.get(key)?;
                    Some(run.environment.values().cloned().collect::<Vec<_>>())
                });
                // A Run taken up from a runner holds secrets its environment here does not.
                let masked = super::credentials::masked_values(state, key);
                environment
                    .unwrap_or_default()
                    .into_iter()
                    .chain(masked)
                    .collect()
            }
        };
        let issued: Vec<&str> = remembered
            .iter()
            .map(String::as_str)
            .filter(|value| !value.is_empty() && value.len() as u64 >= min)
            .collect();
        loop {
            let Some(slot) = self
                .missions
                .lock()
                .ok()
                .map(|mut missions| Arc::clone(missions.entry(key.to_owned()).or_default()))
            else {
                return;
            };
            let Ok(mut held) = slot.held.lock() else {
                return;
            };
            if matches!(*held, Held::Gone) {
                continue;
            }
            if matches!(*held, Held::Unopened) {
                let operation = match owner {
                    Owner::Standing(standing) => Some(standing.operation.clone()),
                    Owner::Mission(_) => state.missions.lock().ok().and_then(|missions| {
                        missions.get(key).and_then(|m| m.operation_id.clone())
                    }),
                };
                let Some(operation) = operation else { return };
                let bound = state.intake.limits().ledgers.line_bytes;
                *held = Held::Open(Box::new(MissionLedger::open(
                    store,
                    key,
                    &operation,
                    issued.iter().map(|value| (*value).to_owned()).collect(),
                    &settings,
                    bound,
                )));
            }
            let Held::Open(ledger) = &mut *held else {
                return;
            };
            // Each Run is issued secrets of its own, and a Mission's next one may write before the one before it
            // has closed: every line brings its Run's, and those of the Runs before stay until the ledger is let go of.
            ledger.add_secrets(issued.iter().copied());
            ledger.ended = false;
            work(ledger);
            let due = ledger.due();
            drop(held);
            if due {
                slot.write(store, |ledger| ledger.due());
            }
            return;
        }
    }

    /// A prompt sent to the Run of `mission` the Station holds.
    pub(super) fn prompt(&self, state: &DaemonState, mission: &str, run: Option<&str>, text: &str) {
        let store = state.intake.as_ref();
        self.record(state, store, mission, Owner::Mission(None), |ledger| {
            ledger.prompt(run, text, unix_now());
        });
    }

    /// An event of a Run of `mission` that was issued `environment`; writes the batch when it is due.
    pub(super) fn event(
        &self,
        state: &DaemonState,
        mission: &str,
        (run, environment): (Option<&str>, Option<&BTreeMap<String, String>>),
        event: &AgentEvent,
    ) {
        let store = state.intake.as_ref();
        let owner = Owner::Mission(environment);
        self.record(state, store, mission, owner, |ledger| {
            ledger.event(run, event, unix_now());
        });
    }

    /// A prompt sent to the standing Run of a charge, typed by the person `from` when one did.
    pub(super) fn standing_prompt(
        &self,
        state: &DaemonState,
        standing: &Standing,
        from: Option<&str>,
        text: &str,
    ) {
        let store = state.intake.as_ref();
        let owner = Owner::Standing(standing);
        self.record(state, store, &standing.ledger, owner, |ledger| {
            ledger.prompt_of(None, from, text, unix_now());
        });
    }

    /// What the person `from` wrote into the turn under way of the standing Run of a charge.
    pub(super) fn standing_said(
        &self,
        state: &DaemonState,
        standing: &Standing,
        from: &str,
        text: &str,
    ) {
        let store = state.intake.as_ref();
        let owner = Owner::Standing(standing);
        self.record(state, store, &standing.ledger, owner, |ledger| {
            ledger.said_by(from, text, unix_now());
        });
    }

    /// An event of the standing Run of a charge.
    pub(super) fn standing_event(
        &self,
        state: &DaemonState,
        standing: &Standing,
        event: &AgentEvent,
    ) {
        let store = state.intake.as_ref();
        let owner = Owner::Standing(standing);
        self.record(state, store, &standing.ledger, owner, |ledger| {
            ledger.event(None, event, unix_now());
        });
    }

    /// Writes what is pending of `mission` when its wait is over, or at once with `all`. With
    /// `all` everything said before the call, but an end that could begin a secret, is in the
    /// Registry, or was refused, on return.
    pub(super) fn flush(&self, state: &DaemonState, mission: &str, all: bool) {
        self.flush_in(state.intake.as_ref(), mission, all);
    }

    fn flush_in(&self, store: &dyn RunLedgerStore, mission: &str, all: bool) {
        if let Some(slot) = self.slot(mission) {
            slot.write(store, |ledger| {
                if all {
                    ledger.release();
                }
                all || ledger.due()
            });
        }
    }

    /// Writes all that every ledger holds: the Station stops.
    pub(super) fn write_all(&self, state: &DaemonState) {
        self.write_all_in(state.intake.as_ref());
    }

    fn write_all_in(&self, store: &dyn RunLedgerStore) {
        let slots: Vec<Arc<Slot>> = self
            .missions
            .lock()
            .map(|missions| missions.values().cloned().collect())
            .unwrap_or_default();
        for slot in slots {
            slot.write(store, |ledger| {
                ledger.write_said();
                true
            });
        }
    }

    /// Writes what is pending of `mission` and lets go of it: its Run ended.
    pub(super) fn close(&self, state: &DaemonState, mission: &str) {
        self.close_in(state.intake.as_ref(), mission);
    }

    fn close_in(&self, store: &dyn RunLedgerStore, mission: &str) {
        let Some(slot) = self.slot(mission) else {
            return;
        };
        let _writing = slot.writing.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(mut held) = slot.held.lock()
            && let Held::Open(ledger) = &mut *held
        {
            ledger.ended = true;
            ledger.write_said();
        }
        slot.write_batch(store, |_| true);
        // It stays when it holds lines still: ones the Registry refused, or a later Run's.
        let Ok(mut missions) = self.missions.lock() else {
            return;
        };
        if !missions
            .get(mission)
            .is_some_and(|other| Arc::ptr_eq(other, &slot))
        {
            return;
        }
        // Never waited for under the book's lock: whoever holds it keeps the ledger.
        let Ok(mut held) = slot.held.try_lock() else {
            return;
        };
        let done = match &*held {
            Held::Open(ledger) => {
                ledger.ended && ledger.pending.is_empty() && ledger.said.is_none()
            }
            Held::Unopened | Held::Gone => true,
        };
        if done {
            *held = Held::Gone;
            missions.remove(mission);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bounds::Limit;
    use crate::directorates::registry::store::FileRegistry;
    use serde_json::Value;
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    const MISSION: &str = "0195f3a0-1111-7000-8000-000000000001";

    fn settings(batch_lines: u32) -> LedgerSettings {
        LedgerSettings {
            batch_lines,
            ..LedgerSettings::default()
        }
    }

    /// Settings under which each piece is a line of its own.
    fn unjoined(batch_lines: u32) -> LedgerSettings {
        LedgerSettings {
            join_bytes: Limit::at(0),
            ..settings(batch_lines)
        }
    }

    fn opened(
        registry: &FileRegistry,
        secrets: &[&str],
        settings: &LedgerSettings,
    ) -> MissionLedger {
        MissionLedger::open(
            registry,
            MISSION,
            "G",
            secrets.iter().map(|s| (*s).to_owned()).collect(),
            settings,
            Limit::UNBOUNDED,
        )
    }

    fn text(words: &str) -> AgentEvent {
        AgentEvent::new(TEXT_EVENT, Some(words.to_owned()))
    }

    fn tool(name: &str) -> AgentEvent {
        let mut event = AgentEvent::new(TOOL_EVENT, None);
        event.tools = vec![name.to_owned()];
        event
    }

    fn done() -> AgentEvent {
        AgentEvent::new(COMPLETED_EVENT, None)
    }

    fn held(lines: Vec<String>) -> crate::directorates::registry::ledgers::RunLedger {
        crate::directorates::registry::ledgers::RunLedger {
            mission: MISSION.into(),
            operation: "G".into(),
            header: format!(
                r#"{{"format":"coqui-acp-history","version":1,"id":"{MISSION}","origin":{{"harness":"ai6"}}}}"#
            ),
            lines,
            cut: 0,
            updated_at: 1.0,
        }
    }

    fn turn(question: &str, answer: &str) -> Vec<String> {
        [
            Line::text_prompt(question),
            Line::update(json!({
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": answer},
            })),
            Line::turn_end(Stop::Acp(StopReason::EndTurn)),
        ]
        .iter()
        .map(|line| line.to_json().unwrap())
        .collect()
    }

    fn budget(window: Option<u64>, compact: bool) -> Budget {
        Budget {
            window,
            compact,
            bytes_per_token: 4,
        }
    }

    /// A harness that runs beside its handler on the Station's own host.
    const HERE: Placement = Placement {
        wrapped: false,
        remote_hands: false,
        own_home: true,
    };
    /// A harness on a Theater, under the detached wrapper.
    const AWAY: Placement = Placement {
        wrapped: true,
        remote_hands: false,
        own_home: true,
    };
    /// A Run working through the Station's Theater tools.
    const HANDS: Placement = Placement {
        wrapped: false,
        remote_hands: true,
        own_home: true,
    };

    #[test]
    fn a_remote_hands_run_gets_the_quoted_replay_and_no_ledger_to_write_a_transcript_from() {
        let ledger = held([turn("first question", "an answer"), turn("second", "more")].concat());
        for handler in ["claude", "codex"] {
            let (start, said) = seed_of(&ledger, handler, budget(None, true), HANDS);
            assert!(
                start.ledger.is_none(),
                "{handler}: no transcript is written"
            );
            assert_eq!(start.compact, None);
            assert_eq!(start.context.len(), 2, "{handler}: {:?}", start.context);
            assert!(
                start.context[0]
                    .lines()
                    .any(|line| line.starts_with('|') && line.contains("first question")),
                "{}",
                start.context[0]
            );
            assert!(said.starts_with("started from the ledger"), "{said}");
        }
    }

    #[test]
    fn a_new_run_is_given_the_history_quoted_and_what_did_not_carry() {
        let ledger = held([turn("first question", "an answer"), turn("second", "more")].concat());
        let (start, said) = seed_of(&ledger, "claude", budget(None, false), AWAY);
        let pieces = start.context;
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        assert!(
            pieces[0]
                .lines()
                .any(|line| line.starts_with('|') && line.contains("first question")),
            "{}",
            pieces[0]
        );
        assert!(pieces[1].starts_with("The history above is what this Mission's earlier Runs"));
        assert!(said.starts_with("started from the ledger"), "{said}");
    }

    #[test]
    fn a_ledger_past_the_window_says_so_and_asks_for_a_compaction() {
        let ledger = held(
            [
                turn("first question", &"x".repeat(2_000)),
                turn("second", "ok"),
            ]
            .concat(),
        );
        let (start, said) = seed_of(&ledger, "codex", budget(Some(1_500), false), AWAY);
        let pieces = start.context;
        assert!(pieces[0].contains("second") && !pieces[0].contains("first question"));
        assert!(
            pieces[1].contains("compact your conversation"),
            "{}",
            pieces[1]
        );
        assert!(said.contains("1 turns left out"), "{said}");
    }

    #[test]
    fn antigravity_is_refused_and_a_broken_ledger_is_not_used() {
        let ledger = held(turn("q", "a"));
        let (start, said) = seed_of(&ledger, "antigravity", budget(None, false), AWAY);
        let pieces = start.context;
        assert!(pieces.is_empty());
        assert!(said.contains("no writer"), "{said}");
        let broken = held(vec!["not json".into()]);
        let (start, said) = seed_of(&broken, "claude", budget(None, false), HERE);
        let pieces = start.context;
        assert!(pieces.is_empty() && said.contains("not used"), "{said}");
    }

    #[test]
    fn a_claude_or_codex_run_beside_its_harness_takes_the_ledger_not_the_text() {
        let ledger = held([turn("first question", "an answer"), turn("second", "more")].concat());
        for handler in ["claude", "codex"] {
            let (start, said) = seed_of(&ledger, handler, budget(None, true), HERE);
            let seed = start.ledger.expect("the handler is given the ledger");
            assert_eq!(seed.document.lines.len(), ledger.lines.len());
            assert!(seed.session.is_none(), "the handler names a fresh session");
            assert!(start.context.is_empty(), "{:?}", start.context);
            assert_eq!(start.compact, None);
            assert!(said.starts_with("started from the ledger"), "{said}");
            // Where the harness runs away from its handler, the history goes as text instead.
            let (remote, _) = seed_of(&ledger, handler, budget(None, true), AWAY);
            assert!(remote.ledger.is_none() && remote.context.len() == 2);
        }
    }

    #[test]
    fn a_ledger_past_the_window_has_the_new_run_compact_first_when_allowed() {
        let ledger = held(
            [
                turn("first question", &"x".repeat(2_000)),
                turn("second", "ok"),
            ]
            .concat(),
        );
        let (compacting, _) = seed_of(&ledger, "codex", budget(Some(1_500), true), HERE);
        assert!(compacting.compact.is_some(), "asked to compact first");
        assert!(
            compacting
                .context
                .iter()
                .all(|piece| !piece.contains("compact your conversation")),
            "{:?}",
            compacting.context
        );
        // Off, or a handler that cannot, the Run is told to compact itself instead.
        let (told, _) = seed_of(&ledger, "codex", budget(Some(1_500), false), HERE);
        assert_eq!(told.compact, None);
        assert!(
            told.context
                .iter()
                .any(|piece| piece.contains("compact your conversation")),
            "{:?}",
            told.context
        );
    }

    fn stored(registry: &FileRegistry) -> coqui_acp_history::Document {
        registry
            .run_ledger(MISSION)
            .unwrap()
            .unwrap()
            .document()
            .unwrap()
    }

    fn methods(document: &coqui_acp_history::Document) -> Vec<&'static str> {
        document
            .lines
            .iter()
            .map(|line| match &line.body {
                Body::Prompt { .. } => "prompt",
                Body::Update { .. } => "update",
                Body::TurnEnd { .. } => "turn_end",
                Body::Compaction { .. } => "compaction",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn a_runs_ledger_matches_its_stream_update_for_update() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &settings(32));
        ledger.prompt(Some("run-1"), "fix the bug", 1.0);
        for event in [
            text("looking"),
            tool("Read"),
            text("found it"),
            tool("Edit"),
            done(),
        ] {
            ledger.event(Some("run-1"), &event, 2.0);
        }
        ledger.write(&registry, 3.0);
        let document = stored(&registry);
        assert_eq!(
            methods(&document),
            ["prompt", "update", "update", "update", "update", "turn_end"]
        );
        let titles: Vec<_> = document
            .lines
            .iter()
            .filter_map(|line| match &line.body {
                Body::Update { update } => update
                    .get("title")
                    .or_else(|| update.pointer("/content/text"))
                    .and_then(Value::as_str),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["looking", "Read", "found it", "Edit"]);
        assert!(document.lines.iter().all(|line| {
            line.meta.as_ref().and_then(|meta| meta.get(RUN_META)) == Some(&json!("run-1"))
        }));
        assert_eq!(document.header.id, MISSION);
    }

    #[test]
    fn the_lines_of_a_ledger_are_fixed_text() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &settings(32));
        ledger.prompt(Some("run-1"), "fix the bug", 1.0);
        let unnamed = AgentEvent::new(TOOL_EVENT, Some("a tool".to_owned()));
        let bare = AgentEvent::new(TOOL_EVENT, None);
        let mut many = tool("Read");
        many.tools.push("Edit".to_owned());
        for event in [
            text("looking"),
            tool("Read"),
            many,
            unnamed,
            bare,
            text("quoted \"text\" and <angle>"),
            AgentEvent::new(FAILED_EVENT, Some("it broke".to_owned())),
        ] {
            ledger.event(Some("run-1"), &event, 86_400.0 * 365.0);
        }
        // A line without a Run names none.
        ledger.event(None, &text("no run"), 5.0);
        ledger.write(&registry, 3.0);
        let document = stored(&registry);
        let mut lines: Vec<String> = document
            .lines
            .iter()
            .map(|line| line.to_json().unwrap())
            .collect();
        let update = document
            .lines
            .iter()
            .find(|line| matches!(line.body, Body::Update { .. }))
            .unwrap();
        lines.push(withheld(update, "redaction refused it").to_json().unwrap());
        crate::golden::check("ledger_lines.txt", &(lines.join("\n") + "\n"));
    }

    #[test]
    fn what_the_harness_said_of_a_turn_is_kept_on_the_line_that_ends_it_and_on_no_other_turn() {
        use crate::directorates::section_00::turn_facts::{Compaction, Subagent, TurnFacts};
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &settings(32));
        ledger.prompt(Some("run-1"), "first", 1.0);
        let first = TurnFacts {
            subagents: vec![Subagent {
                agent_id: Some("a1".into()),
                agent_type: Some("explore".into()),
                text: None,
            }],
            ..TurnFacts::default()
        };
        // A later report of the turn holds all the harness knew by then and replaces the earlier one.
        ledger.event(Some("run-1"), &first.event(), 2.0);
        let facts = TurnFacts {
            compactions: vec![Compaction {
                trigger: Some("auto".into()),
            }],
            ..first
        };
        ledger.event(Some("run-1"), &facts.event(), 2.0);
        ledger.event(Some("run-1"), &done(), 3.0);
        ledger.prompt(Some("run-1"), "second", 4.0);
        ledger.event(Some("run-1"), &done(), 5.0);
        ledger.write(&registry, 6.0);
        let document = stored(&registry);
        let ends: Vec<_> = document
            .lines
            .iter()
            .filter(|line| matches!(line.body, Body::TurnEnd { .. }))
            .collect();
        assert_eq!(ends.len(), 2);
        let first = ends[0]
            .meta
            .as_ref()
            .expect("the first turn's end has meta");
        assert_eq!(first[RUN_META], json!("run-1"), "the Run is still named");
        let tags = &first[TURN_META]["tags"];
        assert_eq!(
            tags["acp:claude:subagents"][0]["agent_type"],
            json!("explore")
        );
        assert_eq!(tags["acp:claude:compactions"][0]["trigger"], json!("auto"));
        assert!(
            ends[1]
                .meta
                .as_ref()
                .is_some_and(|meta| meta.get(TURN_META).is_none()),
            "the next turn starts with no facts"
        );
    }

    /// The subagents a turn's report holds are kept to `[ledger] subagents` and `subagent_text_bytes`,
    /// and the turn's record says how much was left out.
    #[test]
    fn a_turn_reports_subagents_past_the_settings_are_left_out_and_counted() {
        use crate::directorates::section_00::turn_facts::{Subagent, TurnFacts};
        let one = |id: &str| Subagent {
            agent_id: Some(id.into()),
            agent_type: None,
            text: Some("abcdefghij".into()),
        };
        let reported = TurnFacts {
            subagents: vec![one("a1"), one("a2"), one("a3")],
            ..TurnFacts::default()
        };
        let tags_of = |settings: &LedgerSettings| {
            let directory = tempfile::tempdir().unwrap();
            let registry = FileRegistry::open(directory.path());
            let mut ledger = opened(&registry, &[], settings);
            ledger.prompt(Some("run-1"), "first", 1.0);
            ledger.event(Some("run-1"), &reported.event(), 2.0);
            ledger.event(Some("run-1"), &done(), 3.0);
            ledger.write(&registry, 4.0);
            let document = stored(&registry);
            let end = document
                .lines
                .iter()
                .find(|line| matches!(line.body, Body::TurnEnd { .. }))
                .expect("a turn end")
                .meta
                .clone()
                .expect("meta");
            end[TURN_META]["tags"].clone()
        };
        let shipped = tags_of(&settings(32));
        assert_eq!(shipped["acp:claude:subagents"].as_array().unwrap().len(), 3);
        assert!(shipped.get("acp:ai6:truncated").is_none(), "{shipped}");
        let mut few = settings(32);
        few.subagents = Limit::at(2);
        few.subagent_text_bytes = Limit::at(4);
        let cut = tags_of(&few);
        let kept = cut["acp:claude:subagents"].as_array().unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0]["text"], json!("abcd"));
        assert_eq!(cut["acp:ai6:truncated"], json!(3), "one left out, two cut");
    }

    #[test]
    fn a_report_that_arrives_after_its_turn_ended_is_not_kept_for_the_next_turn() {
        use crate::directorates::section_00::turn_facts::{Compaction, TurnFacts};
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &settings(32));
        ledger.prompt(Some("run-1"), "first", 1.0);
        ledger.event(Some("run-1"), &done(), 2.0);
        let late = TurnFacts {
            compactions: vec![Compaction { trigger: None }],
            ..TurnFacts::default()
        };
        ledger.event(Some("run-1"), &late.event(), 3.0);
        ledger.prompt(Some("run-1"), "second", 4.0);
        ledger.event(Some("run-1"), &done(), 5.0);
        ledger.write(&registry, 6.0);
        let document = stored(&registry);
        let ends: Vec<_> = document
            .lines
            .iter()
            .filter(|line| matches!(line.body, Body::TurnEnd { .. }))
            .collect();
        assert!(
            ends.iter().all(|end| end
                .meta
                .as_ref()
                .is_some_and(|meta| meta.get(TURN_META).is_none())),
            "{ends:?}"
        );
    }

    #[test]
    fn a_station_killed_mid_turn_leaves_the_ledger_up_to_its_last_batch() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &unjoined(3));
        ledger.prompt(Some("run-1"), "go", 1.0);
        for index in 0..5 {
            ledger.event(Some("run-1"), &text(&format!("part {index}")), 2.0);
            if ledger.due() {
                ledger.write(&registry, 2.0);
            }
        }
        // The Station dies here: the lines after the last batch were never written.
        drop(ledger);
        let document = stored(&registry);
        assert_eq!(
            methods(&document),
            ["prompt", "update", "update", "update", "update", "update"]
        );
        assert!(
            document.check().unwrap().open_turn,
            "the turn was cut short, not ended"
        );
        // A new Station continues the ledger, its turn still open.
        let mut next = opened(&registry, &[], &unjoined(3));
        next.event(Some("run-2"), &done(), 4.0);
        next.write(&registry, 4.0);
        let document = stored(&registry);
        assert_eq!(methods(&document).last(), Some(&"turn_end"));
        assert!(!document.check().unwrap().open_turn);
    }

    #[test]
    fn an_issued_secret_is_redacted_and_counted_and_kept_with_the_setting_off() {
        let secret = "tok-0123456789abcdef";
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[secret], &settings(32));
        ledger.prompt(Some("run-1"), "use it", 1.0);
        ledger.event(Some("run-1"), &text(&format!("the token is {secret}")), 2.0);
        ledger.event(Some("run-1"), &done(), 2.0);
        ledger.write(&registry, 3.0);
        let held = registry.run_ledger(MISSION).unwrap().unwrap();
        assert!(!held.text().contains(secret), "{}", held.text());
        let document = held.document().unwrap();
        assert_eq!(document.header.redacted.map(|mark| mark.replaced), Some(1));

        let other = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(other.path());
        let mut unredacted = settings(32);
        unredacted.redact_issued_secrets = false;
        let mut station = crate::directorates::m::config::StationRuntime::default();
        station.ledger.redact_issued_secrets = false;
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_record(
                crate::directorates::m::config::ConfigRecord::Station,
                crate::directorates::m::config::ConfigRecord::SINGLETON_KEY,
                None,
                &guatiao::ToValue::to_value(&station).unwrap(),
            )
            .unwrap();
        assert_eq!(
            findings.places(),
            [("station", "ledger.redact_issued_secrets")]
        );
        let mut ledger = opened(&registry, &[secret], &unredacted);
        ledger.prompt(Some("run-1"), "use it", 1.0);
        ledger.event(Some("run-1"), &text(&format!("the token is {secret}")), 2.0);
        ledger.write(&registry, 3.0);
        let held = registry.run_ledger(MISSION).unwrap().unwrap();
        assert!(held.text().contains(secret));
        assert!(held.document().unwrap().header.redacted.is_none());
    }

    #[test]
    fn a_secret_that_lies_across_two_pieces_is_redacted() {
        let secret = "tok-0123456789abcdef";
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[secret], &settings(1));
        ledger.prompt(Some("run-1"), "use it", 1.0);
        ledger.event(Some("run-1"), &text("the token is tok-012345"), 2.0);
        // A batch is written between the two pieces.
        ledger.write(&registry, 2.0);
        ledger.event(Some("run-1"), &text("6789abcdef, see tok-"), 2.0);
        ledger.event(Some("run-1"), &tool("Read"), 2.0);
        ledger.event(Some("run-1"), &text("and tok-01"), 2.0);
        ledger.event(Some("run-1"), &done(), 2.0);
        ledger.write(&registry, 3.0);
        let held = registry.run_ledger(MISSION).unwrap().unwrap();
        let all = held.text();
        assert!(!all.contains("tok-012345"), "{all}");
        assert!(!all.contains("6789abcdef"), "{all}");
        let document = held.document().unwrap();
        assert_eq!(document.header.redacted.map(|mark| mark.replaced), Some(1));
        // What could have begun a secret and did not is written, where it was said.
        assert_eq!(
            told(&all),
            "the token is [redacted], see tok-<tool>and tok-01",
            "{all}"
        );
        assert!(all.lines().last().unwrap().contains("turn_end"), "{all}");
    }

    /// What a ledger's text says, in order: each message's words, and `<tool>` for a call.
    fn told(all: &str) -> String {
        all.lines()
            .filter_map(|line| {
                let line: Value = serde_json::from_str(line).ok()?;
                let update = &line["params"]["update"];
                match update["sessionUpdate"].as_str()? {
                    "tool_call" => Some("<tool>".to_owned()),
                    _ => update["content"]["text"].as_str().map(str::to_owned),
                }
            })
            .collect()
    }

    #[test]
    fn what_was_held_for_a_secret_is_written_when_the_run_ends() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &["tok-0123456789abcdef"], &settings(32));
        ledger.prompt(Some("run-1"), "use it", 1.0);
        ledger.event(Some("run-1"), &text("cut off at tok-01"), 2.0);
        let book = LedgerBook::default();
        book.missions.lock().unwrap().insert(
            MISSION.to_owned(),
            Arc::new(Slot {
                held: Mutex::new(Held::Open(Box::new(ledger))),
                ..Slot::default()
            }),
        );
        book.close_in(&registry, MISSION);
        let all = registry.run_ledger(MISSION).unwrap().unwrap().text();
        assert_eq!(told(&all), "cut off at tok-01", "{all}");
    }

    #[test]
    fn after_a_compaction_the_context_is_the_summary_and_the_turns_since() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &settings(32));
        let compacted = |summary: &str| {
            SessionChange {
                trigger: Some("auto".into()),
                tokens_before: Some(900),
                ..SessionChange::default()
            }
            .event(COMPACTED_EVENT, Some(summary.to_owned()))
        };
        ledger.prompt(Some("r"), "first", 1.0);
        ledger.event(Some("r"), &text("one"), 1.0);
        ledger.event(Some("r"), &done(), 1.0);
        ledger.event(Some("r"), &compacted("SUMMARY ONE"), 2.0);
        ledger.prompt(Some("r"), "second", 3.0);
        ledger.event(Some("r"), &done(), 3.0);
        ledger.event(Some("r"), &compacted("SUMMARY TWO"), 4.0);
        ledger.prompt(Some("r"), "third", 5.0);
        ledger.event(Some("r"), &text("three"), 5.0);
        ledger.event(Some("r"), &done(), 5.0);
        ledger.write(&registry, 6.0);
        let document = stored(&registry);
        let seed = document.seed();
        assert_eq!(
            seed.summary,
            Some("SUMMARY TWO"),
            "a later boundary supersedes an earlier"
        );
        assert_eq!(seed.turns(), 1, "only the turn since");
    }

    #[test]
    fn a_line_past_its_bound_is_replaced_by_a_note_and_a_new_prompt_ends_an_open_turn() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = MissionLedger::open(
            &registry,
            MISSION,
            "G",
            Vec::new(),
            &settings(32),
            Limit::at(400),
        );
        ledger.prompt(Some("r"), "a", 1.0);
        ledger.event(Some("r"), &text(&"x".repeat(2_000)), 1.0);
        ledger.prompt(Some("r"), "b", 2.0);
        ledger.write(&registry, 3.0);
        let held = registry.run_ledger(MISSION).unwrap().unwrap();
        assert!(held.text().len() < 1_500, "{}", held.text().len());
        assert!(held.text().contains("left out of the ledger"));
        let document = held.document().unwrap();
        assert_eq!(
            methods(&document),
            ["prompt", "update", "turn_end", "prompt"]
        );
    }

    /// A Station whose limits `change` sets, over the test Station.
    fn state_with(
        root: &std::path::Path,
        change: impl FnOnce(&mut crate::station::limits::StationLimits),
    ) -> DaemonState {
        let mut state =
            super::super::tests::test_state(root, "", "[agent.007]\nhandler = \"mock-agent\"\n");
        let mut limits = crate::station::limits::StationLimits::default();
        change(&mut limits);
        state.station = state.station.clone().into_builder().limits(limits).build();
        state
    }

    fn store(state: &DaemonState, ledger: &crate::directorates::registry::ledgers::RunLedger) {
        state
            .intake
            .append_run_ledger(&LedgerWrite::new(
                &ledger.mission,
                &ledger.operation,
                &ledger.header,
                &ledger.lines,
                1.0,
            ))
            .unwrap();
    }

    #[test]
    fn a_ledger_is_given_only_to_a_run_of_the_operation_that_owns_it() {
        let root = tempfile::tempdir().unwrap();
        let state = state_with(root.path(), |_| {});
        store(&state, &held(turn("first question", "an answer")));
        let given = |operation: Option<&str>| {
            new_run_start(&state, operation, MISSION, "claude", (HERE, true))
        };
        assert!(given(Some("G")).ledger.is_some());
        let other = given(Some("H"));
        assert!(other.ledger.is_none() && other.context.is_empty());
        let none = given(None);
        assert!(none.ledger.is_none() && none.context.is_empty());
    }

    #[test]
    fn a_station_that_starts_fresh_never_asks_a_seeded_run_to_compact() {
        let big = held(
            [
                turn("first question", &"x".repeat(2_000)),
                turn("second", "ok"),
            ]
            .concat(),
        );
        let compacting = |mode: CompactionMode| {
            let root = tempfile::tempdir().unwrap();
            let state = state_with(root.path(), |limits| {
                limits.ledger.seed_bytes = Limit::at(1_500);
                limits.harness.compaction = mode;
            });
            store(&state, &big);
            new_run_start(&state, Some("G"), MISSION, "codex", (HERE, true))
        };
        assert!(compacting(CompactionMode::InSession).compact.is_some());
        let fresh = compacting(CompactionMode::Fresh);
        assert_eq!(fresh.compact, None);
        assert!(
            fresh
                .context
                .iter()
                .any(|piece| piece.contains("compact your conversation")),
            "the Run is told to compact itself instead: {:?}",
            fresh.context
        );
    }

    #[test]
    fn a_home_that_may_not_take_a_transcript_gets_the_replay() {
        let ledger = held([turn("first question", "an answer"), turn("second", "more")].concat());
        let borrowed = Placement {
            own_home: false,
            ..HERE
        };
        for handler in ["claude", "codex"] {
            let (start, _) = seed_of(&ledger, handler, budget(None, true), borrowed);
            assert!(
                start.ledger.is_none(),
                "{handler}: nothing is written there"
            );
            assert_eq!(start.context.len(), 2, "{handler}: {:?}", start.context);
        }
    }

    #[test]
    fn only_the_fitted_lines_go_to_the_handler_and_the_token_count_follows_the_setting() {
        let ledger = held(
            [
                turn("first question", &"x".repeat(2_000)),
                turn("second", "ok"),
            ]
            .concat(),
        );
        let (start, _) = seed_of(&ledger, "codex", budget(Some(1_500), true), HERE);
        let sent = start.ledger.expect("the handler is given the ledger");
        let sent_lines = sent.document.lines.clone();
        assert_eq!(sent_lines.len(), 3, "the newest turn only: {sent_lines:?}");
        assert!(sent_lines.iter().all(|line| {
            !line
                .to_json()
                .expect("a line is written")
                .contains("first question")
        }));
        let sized = |per: u64| {
            let budget = Budget {
                bytes_per_token: per,
                ..budget(Some(1_500), true)
            };
            seed_of(&ledger, "codex", budget, HERE).0.compact.unwrap()
        };
        let (small, large) = (sized(2), sized(8));
        // Four times the bytes to a token is a quarter of the tokens, to the rounding.
        assert!((small.0 / 4).abs_diff(large.0) <= 1, "{small:?} {large:?}");
        assert!((small.1 / 4).abs_diff(large.1) <= 1, "{small:?} {large:?}");
        assert!(small.0 > large.0 * 3);
    }

    #[test]
    fn a_charge_ledger_is_named_apart_from_every_mission_and_only_an_operations_has_one() {
        let standing = Standing::of("charge--operation-G", Some("G")).unwrap();
        assert!(!standing.ledger.is_empty() && standing.operation == "G");
        // A Mission's key keeps to letters, digits and `_.-`, which the charge's does not.
        let brief: crate::directorates::registry::store::Brief = serde_json::from_value(json!({
            "title": "t", "source": "charge", "id": "-operation-G", "operation": "G",
        }))
        .unwrap();
        assert_ne!(brief.key(), standing.ledger);
        assert!(standing.ledger.contains(':') && !brief.key().contains(':'));
        assert_eq!(Standing::of("charge--station-s", None), None);
        assert_eq!(Standing::of("charge--m", Some("")), None);
    }

    #[test]
    fn a_secret_issued_after_the_ledger_opened_is_redacted_too() {
        let secret = "tok-0123456789abcdef";
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &settings(32));
        ledger.add_secrets([secret]);
        ledger.prompt(None, "use it", 1.0);
        ledger.event(None, &text(&format!("the token is {secret}")), 2.0);
        ledger.event(None, &done(), 2.0);
        ledger.write(&registry, 3.0);
        let held = registry.run_ledger(MISSION).unwrap().unwrap();
        assert!(!held.text().contains(secret), "{}", held.text());
    }

    /// Puts a Run issued `secret` in the place of the Mission's Run, and returns its environment.
    fn hold_run(state: &DaemonState, secret: &str) -> BTreeMap<String, String> {
        use super::super::test_support::quiet_run_state;
        let (other, _) = quiet_run_state(MISSION, super::super::missions::RunGate::default());
        let mut operation = other.runs.lock().unwrap().remove(MISSION).unwrap();
        operation.environment = BTreeMap::from([("WORK_TOKEN".to_owned(), secret.to_owned())]);
        let environment = operation.environment.clone();
        let mut runs = state.runs.lock().unwrap();
        runs.insert(MISSION.to_owned(), operation);
        environment
    }

    /// A Station with the Mission `MISSION` of Operation `G`.
    fn state_of_a_mission(root: &std::path::Path) -> DaemonState {
        let state = state_with(root, |_| {});
        state
            .missions
            .lock()
            .unwrap()
            .create(
                crate::MissionId::try_new(MISSION).unwrap(),
                Some("G".to_owned()),
                "work".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        state
    }

    const OLD: &str = "tok-old-0123456789abcdef";
    const NEW: &str = "tok-new-0123456789abcdef";

    #[test]
    fn a_next_run_that_starts_before_the_one_before_closes_has_its_own_secrets_replaced() {
        let root = tempfile::tempdir().unwrap();
        let state = state_of_a_mission(root.path());
        let (one, two) = ((Some("run-1"), OLD), (Some("run-2"), NEW));
        let old = hold_run(&state, one.1);
        state.ledgers.prompt(&state, MISSION, one.0, "first");
        // The Mission is given its next Run while the pump of the last one still reads.
        let new = hold_run(&state, two.1);
        let prompt = format!("use {NEW}");
        state.ledgers.prompt(&state, MISSION, two.0, &prompt);
        let both = text(&format!("{NEW} is not {OLD}"));
        let ledgers = &state.ledgers;
        ledgers.event(&state, MISSION, (two.0, Some(&new)), &both);
        ledgers.event(&state, MISSION, (one.0, Some(&old)), &both);
        ledgers.flush(&state, MISSION, true);
        let held = state.intake.run_ledger(MISSION).unwrap().unwrap();
        assert_eq!(
            held.lines.len(),
            5,
            "a turn cut, and none lost: {}",
            held.text()
        );
        for secret in [OLD, NEW] {
            assert!(!held.text().contains(secret), "{}", held.text());
        }
    }

    #[test]
    fn a_late_line_of_a_run_is_masked_in_the_ledger_the_next_one_opened() {
        let root = tempfile::tempdir().unwrap();
        let state = state_of_a_mission(root.path());
        // The first Run had said nothing yet when the next took its place.
        let old = hold_run(&state, OLD);
        hold_run(&state, NEW);
        state
            .ledgers
            .prompt(&state, MISSION, Some("run-2"), "go on");
        let late = text(&format!("the token was {OLD}"));
        let of = (Some("run-1"), Some(&old));
        state.ledgers.event(&state, MISSION, of, &late);
        state.ledgers.flush(&state, MISSION, true);
        let held = state.intake.run_ledger(MISSION).unwrap().unwrap();
        assert!(held.text().contains("the token was"), "{}", held.text());
        assert!(!held.text().contains(OLD), "{}", held.text());
    }

    /// A Registry that takes a second over every ledger write of one Mission, and refuses the
    /// next write of any when told to.
    struct SlowStore {
        held: FileRegistry,
        slow: String,
        /// Told as each slow write begins.
        began: Mutex<std::sync::mpsc::Sender<()>>,
        /// Slow writes that have returned.
        answered: AtomicUsize,
        refuse: AtomicBool,
    }

    impl SlowStore {
        fn new(root: &std::path::Path, slow: &str) -> (Arc<Self>, std::sync::mpsc::Receiver<()>) {
            let (began, begun) = std::sync::mpsc::channel();
            let store = Self {
                held: FileRegistry::open(root.join("slow")),
                slow: slow.to_owned(),
                began: Mutex::new(began),
                answered: AtomicUsize::new(0),
                refuse: AtomicBool::new(false),
            };
            (Arc::new(store), begun)
        }

        fn lines(&self, key: &str) -> Vec<String> {
            self.held
                .run_ledger(key)
                .unwrap()
                .map_or_else(Vec::new, |held| held.lines)
        }
    }

    impl RunLedgerStore for SlowStore {
        fn append_run_ledger(&self, write: &LedgerWrite<'_>) -> std::io::Result<()> {
            let slow = write.mission == self.slow;
            if slow {
                let _ = self.began.lock().unwrap().send(());
                std::thread::sleep(Duration::from_secs(1));
            }
            let refused = self.refuse.swap(false, Ordering::SeqCst);
            let written = if refused {
                Err(std::io::Error::other("refused"))
            } else {
                self.held.append_run_ledger(write)
            };
            if slow {
                self.answered.fetch_add(1, Ordering::SeqCst);
            }
            written
        }

        fn run_ledger(
            &self,
            mission: &str,
        ) -> std::io::Result<Option<crate::directorates::registry::ledgers::RunLedger>> {
            self.held.run_ledger(mission)
        }
    }

    /// A Station whose ledgers are written only when a test says so, or with `batch_lines` lines.
    fn batching_state(root: &std::path::Path, batch_lines: u32) -> Arc<DaemonState> {
        Arc::new(state_with(root, |limits| {
            limits.ledger.batch_lines = batch_lines;
            limits.ledger.batch_wait = crate::bounds::Seconds(Duration::from_secs(600));
        }))
    }

    fn standing(name: &str) -> Standing {
        Standing::of(name, Some("G")).unwrap()
    }

    fn ask(state: &DaemonState, store: &SlowStore, of: &Standing, question: &str) {
        let owner = Owner::Standing(of);
        state
            .ledgers
            .record(state, store, &of.ledger, owner, |ledger| {
                ledger.prompt(None, question, unix_now());
            });
    }

    /// The questions a ledger's lines ask, in order.
    fn asked(lines: &[String]) -> Vec<&str> {
        ["first", "second", "third", "fourth"]
            .into_iter()
            .flat_map(|word| {
                lines
                    .iter()
                    .enumerate()
                    .filter(move |(_, line)| line.contains(&format!("{word} question")))
                    .map(move |(at, _)| (at, word))
            })
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_values()
            .collect()
    }

    #[test]
    fn a_slow_write_of_one_runs_ledger_holds_up_no_other_runs() {
        let root = tempfile::tempdir().unwrap();
        let state = batching_state(root.path(), 1);
        let (slow, other) = (standing("charge-a"), standing("charge-b"));
        let (store, begun) = SlowStore::new(root.path(), &slow.ledger);
        let writer = {
            let (state, store, slow) = (state.clone(), store.clone(), slow.clone());
            std::thread::spawn(move || ask(&state, &store, &slow, "first question"))
        };
        begun.recv_timeout(Duration::from_secs(30)).unwrap();
        // Another Run's line is queued and written, and its ledger let go of, while the slow
        // write is still out.
        ask(&state, &store, &other, "second question");
        assert_eq!(asked(&store.lines(&other.ledger)), ["second"]);
        state.ledgers.flush_in(store.as_ref(), &other.ledger, true);
        state.ledgers.close_in(store.as_ref(), &other.ledger);
        assert_eq!(
            store.answered.load(Ordering::SeqCst),
            0,
            "they waited for it"
        );
        writer.join().unwrap();
        assert_eq!(asked(&store.lines(&slow.ledger)), ["first"]);
    }

    #[test]
    fn a_refused_write_keeps_its_lines_in_order_before_those_queued_meanwhile() {
        let root = tempfile::tempdir().unwrap();
        let state = batching_state(root.path(), 100);
        let run = standing("charge-a");
        let (store, begun) = SlowStore::new(root.path(), &run.ledger);
        ask(&state, &store, &run, "first question");
        store.refuse.store(true, Ordering::SeqCst);
        let flush = || {
            let (state, store, key) = (state.clone(), store.clone(), run.ledger.clone());
            std::thread::spawn(move || state.ledgers.flush_in(store.as_ref(), &key, true))
        };
        let refused = flush();
        begun.recv_timeout(Duration::from_secs(30)).unwrap();
        // Queued while the first is out, and two more flushes meet on it.
        ask(&state, &store, &run, "second question");
        assert_eq!(store.answered.load(Ordering::SeqCst), 0, "it waited");
        let (one, two) = (flush(), flush());
        for flushed in [refused, one, two] {
            flushed.join().unwrap();
        }
        let lines = store.lines(&run.ledger);
        assert_eq!(asked(&lines), ["first", "second"], "{lines:?}");
    }

    #[test]
    fn a_close_waits_for_its_own_write_and_keeps_what_the_registry_refused() {
        let root = tempfile::tempdir().unwrap();
        let state = batching_state(root.path(), 100);
        let run = standing("charge-a");
        let (store, begun) = SlowStore::new(root.path(), &run.ledger);
        ask(&state, &store, &run, "first question");
        let flushed = {
            let (state, store, key) = (state.clone(), store.clone(), run.ledger.clone());
            std::thread::spawn(move || state.ledgers.flush_in(store.as_ref(), &key, true))
        };
        begun.recv_timeout(Duration::from_secs(30)).unwrap();
        ask(&state, &store, &run, "second question");
        state.ledgers.close_in(store.as_ref(), &run.ledger);
        flushed.join().unwrap();
        assert_eq!(asked(&store.lines(&run.ledger)), ["first", "second"]);
        assert!(state.ledgers.slot(&run.ledger).is_none(), "let go of");

        ask(&state, &store, &run, "third question");
        store.refuse.store(true, Ordering::SeqCst);
        state.ledgers.close_in(store.as_ref(), &run.ledger);
        assert_eq!(asked(&store.lines(&run.ledger)), ["first", "second"]);
        ask(&state, &store, &run, "fourth question");
        state.ledgers.close_in(store.as_ref(), &run.ledger);
        assert_eq!(
            asked(&store.lines(&run.ledger)),
            ["first", "second", "third", "fourth"]
        );
        assert!(state.ledgers.slot(&run.ledger).is_none(), "let go of");
    }

    #[test]
    fn lines_the_registry_does_not_take_are_kept_to_the_setting_and_the_ledger_says_how_many_went()
    {
        let root = tempfile::tempdir().unwrap();
        let (store, _begun) = SlowStore::new(root.path(), "none");
        let mut few = unjoined(100);
        few.held_lines = Limit::at(3);
        let mut ledger = opened(&store.held, &[], &few);
        ledger.prompt(None, "go", 1.0);
        for index in 0..5 {
            ledger.event(None, &text(&format!("part {index}")), 2.0);
        }
        store.refuse.store(true, Ordering::SeqCst);
        ledger.write(store.as_ref(), 3.0);
        assert!(store.lines(MISSION).is_empty(), "refused");
        ledger.event(None, &text("part 5"), 4.0);
        ledger.write(store.as_ref(), 5.0);
        let lines = store.lines(MISSION);
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(
            lines[0]
                .contains("[left out of the ledger: 4 lines the Registry did not take in time]"),
            "{lines:?}"
        );
        for (line, part) in lines[1..].iter().zip(["part 3", "part 4", "part 5"]) {
            assert!(line.contains(part), "{lines:?}");
        }
        // What was told is not told again.
        ledger.event(None, &text("part 6"), 6.0);
        ledger.write(store.as_ref(), 7.0);
        assert_eq!(store.lines(MISSION).len(), 5);
        // Taken again, the Registry is asked for every line, however many wait for one write.
        for index in 7..12 {
            ledger.event(None, &text(&format!("part {index}")), 8.0);
        }
        ledger.write(store.as_ref(), 9.0);
        assert_eq!(store.lines(MISSION).len(), 10);
    }

    #[test]
    fn a_ledger_whose_writes_are_taken_loses_no_line_whatever_the_number_held() {
        let root = tempfile::tempdir().unwrap();
        let (store, _begun) = SlowStore::new(root.path(), "none");
        let mut one = unjoined(100);
        one.held_lines = Limit::at(1);
        let mut ledger = opened(&store.held, &[], &one);
        ledger.prompt(None, "go", 1.0);
        for index in 0..5 {
            ledger.event(None, &text(&format!("part {index}")), 2.0);
        }
        ledger.write(store.as_ref(), 3.0);
        let lines = store.lines(MISSION);
        assert_eq!(lines.len(), 6, "{lines:?}");
        assert!(
            lines.iter().all(|line| !line.contains("left out")),
            "{lines:?}"
        );
    }

    /// Settings under which the held text waits until something else writes it.
    fn held_long() -> LedgerSettings {
        LedgerSettings {
            join_wait: crate::bounds::Seconds(Duration::from_secs(600)),
            batch_wait: crate::bounds::Seconds(Duration::from_secs(600)),
            ..settings(1_000)
        }
    }

    /// The words of each of the agent's lines, in order, and `<tool>` for a call.
    fn said_lines(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .map(|line| told(line))
            .filter(|words| !words.is_empty())
            .collect()
    }

    fn lines_of(registry: &FileRegistry) -> Vec<String> {
        registry
            .run_ledger(MISSION)
            .unwrap()
            .map_or_else(Vec::new, |held| held.lines)
    }

    #[test]
    fn pieces_are_one_line_until_something_else_of_the_run_writes_them() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &held_long());
        ledger.prompt(Some("run-1"), "go", 1.0);
        let breaks = [
            tool("Read"),
            AgentEvent::new("permission", Some("may I".to_owned())),
            AgentEvent::new("own_turn", None),
            done(),
        ];
        for (index, event) in breaks.iter().enumerate() {
            ledger.event(Some("run-1"), &text("pie"), 2.0 + index as f64);
            // What only counts or says it is busy ends no line.
            for quiet in ["usage", "model-usage", "working"] {
                ledger.event(Some("run-1"), &AgentEvent::new(quiet, None), 2.0);
            }
            ledger.event(Some("run-1"), &text("ces"), 9.0);
            assert!(!ledger.due(), "held, and nothing due");
            ledger.event(Some("run-1"), event, 9.0);
            assert!(ledger.said.is_none(), "{}", event.kind);
        }
        ledger.event(Some("run-1"), &text("of one "), 9.0);
        ledger.event(Some("run-2"), &text("of another"), 9.0);
        ledger.prompt(Some("run-2"), "next", 10.0);
        ledger.write(&registry, 11.0);
        let lines = lines_of(&registry);
        assert_eq!(
            said_lines(&lines),
            [
                "pieces",
                "<tool>",
                "pieces",
                "pieces",
                "pieces",
                "of one ",
                "of another"
            ],
            "{lines:?}"
        );
        let document = stored(&registry);
        assert_eq!(
            document.lines[1].at.as_deref(),
            Some(stamp(2.0).as_str()),
            "a line's time is its first piece's"
        );
        assert_eq!(
            document.lines[1]
                .meta
                .as_ref()
                .and_then(|meta| meta.get(RUN_META)),
            Some(&json!("run-1"))
        );
    }

    #[test]
    fn held_pieces_are_written_when_they_waited_or_grew_enough() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut waited = held_long();
        waited.join_wait = crate::bounds::Seconds(Duration::from_millis(500));
        let mut ledger = opened(&registry, &[], &waited);
        ledger.event(None, &text("slow "), 1.0);
        ledger.event(None, &text("stream"), 1.0);
        assert!(!ledger.due());
        std::thread::sleep(Duration::from_millis(600));
        assert!(ledger.due());
        let batch = ledger.take().expect("the held text is written");
        assert_eq!(said_lines(&batch.lines), ["slow stream"]);
        ledger.settle(batch, Ok(()));
        assert!(!ledger.due() && ledger.take().is_none());

        let mut grown = held_long();
        grown.join_bytes = Limit::at(8);
        let mut ledger = opened(&registry, &[], &grown);
        ledger.event(None, &text("four"), 1.0);
        assert!(!ledger.due());
        ledger.event(None, &text("more"), 1.0);
        assert!(ledger.due(), "written at once");
        ledger.event(None, &text("x"), 1.0);
        let batch = ledger.take().expect("the full line is written");
        assert_eq!(said_lines(&batch.lines), ["fourmore"]);
        assert!(!ledger.due(), "the next line waits its own turn");
    }

    #[test]
    fn a_joined_line_never_passes_the_bound_of_a_line() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = MissionLedger::open(
            &registry,
            MISSION,
            "G",
            Vec::new(),
            &held_long(),
            Limit::at(400),
        );
        // Escaped, each of these takes two bytes.
        for _ in 0..300 {
            ledger.event(None, &text("\n\n"), 1.0);
        }
        ledger.event(None, &done(), 1.0);
        ledger.write(&registry, 2.0);
        let lines = lines_of(&registry);
        assert!(lines.iter().all(|line| line.len() <= 400), "{lines:?}");
        assert_eq!(told(&lines.join("\n")), "\n".repeat(600));
    }

    #[test]
    fn a_secret_in_pieces_is_redacted_in_the_joined_line_and_across_a_write() {
        let secret = "tok-0123456789abcdef";
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[secret], &held_long());
        for piece in ["a ", "tok-", "0123", "4567", "89ab", "cdef", " b tok-01"] {
            ledger.event(None, &text(piece), 1.0);
        }
        // Written while the answer goes on: the end that could begin the secret stays.
        ledger.write(&registry, 2.0);
        assert_eq!(said_lines(&lines_of(&registry)), ["a [redacted] b "]);
        for piece in ["23456789abc", "def c"] {
            ledger.event(None, &text(piece), 3.0);
        }
        ledger.event(None, &tool("Read"), 3.0);
        ledger.write(&registry, 4.0);
        let lines = lines_of(&registry);
        assert_eq!(
            said_lines(&lines),
            ["a [redacted] b ", "[redacted] c", "<tool>"],
            "{lines:?}"
        );
        assert_eq!(
            stored(&registry).header.redacted.map(|mark| mark.replaced),
            Some(2)
        );
    }

    #[test]
    fn a_crash_loses_what_is_held_and_nothing_written_before_it() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &held_long());
        ledger.prompt(Some("run-1"), "go", 1.0);
        ledger.event(Some("run-1"), &text("written"), 2.0);
        ledger.write(&registry, 2.0);
        ledger.event(Some("run-1"), &text("held"), 3.0);
        drop(ledger);
        assert_eq!(said_lines(&lines_of(&registry)), ["written"]);
    }

    #[test]
    fn a_stop_writes_what_every_ledger_holds() {
        let root = tempfile::tempdir().unwrap();
        let state = batching_state(root.path(), 100);
        let (store, _begun) = SlowStore::new(root.path(), "none");
        let runs = [standing("charge-a"), standing("charge-b")];
        for run in &runs {
            let owner = Owner::Standing(run);
            state
                .ledgers
                .record(&state, store.as_ref(), &run.ledger, owner, |ledger| {
                    ledger.event(None, &text("half a sentence"), 1.0);
                });
        }
        state.ledgers.write_all_in(store.as_ref());
        for run in &runs {
            assert_eq!(said_lines(&store.lines(&run.ledger)), ["half a sentence"]);
        }
    }

    #[test]
    fn a_page_of_a_conversation_and_its_line_numbers_hold_with_joined_pieces() {
        let directory = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(directory.path());
        let mut ledger = opened(&registry, &[], &held_long());
        for question in ["one", "two"] {
            ledger.prompt_of(None, Some("ana"), question, 1.0);
            for piece in ["ans", "wer ", question] {
                ledger.event(None, &text(piece), 2.0);
            }
            ledger.event(None, &done(), 3.0);
        }
        ledger.write(&registry, 4.0);
        let held = registry.run_ledger(MISSION).unwrap().unwrap();
        let newest = held.conversation("ana", None, Limit::at(1)).unwrap();
        assert_eq!((newest.before, newest.frames[0].seq), (Some(4), 4));
        let older = held
            .conversation("ana", newest.before, Limit::at(1))
            .unwrap();
        assert_eq!(older.frames[0].seq, 1);
        assert!(
            older
                .frames
                .iter()
                .any(|frame| format!("{frame:?}").contains("answer one")),
            "{:?}",
            older.frames
        );
    }

    /// A Registry that counts the ledger writes it takes.
    struct Counted {
        held: FileRegistry,
        writes: AtomicUsize,
    }

    impl RunLedgerStore for Counted {
        fn append_run_ledger(&self, write: &LedgerWrite<'_>) -> std::io::Result<()> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            self.held.append_run_ledger(write)
        }

        fn run_ledger(
            &self,
            mission: &str,
        ) -> std::io::Result<Option<crate::directorates::registry::ledgers::RunLedger>> {
            self.held.run_ledger(mission)
        }
    }

    /// An answer of 5,000 letters in pieces of 4, at once and at 100 pieces a second, under
    /// each piece a line and under the defaults. `--nocapture` prints the counts.
    #[test]
    fn an_answer_of_small_pieces_is_few_rows_and_writes() {
        let measured = |settings: &LedgerSettings, every: Duration| {
            let root = tempfile::tempdir().unwrap();
            let state = state_with(root.path(), |limits| limits.ledger = settings.clone());
            let store = Counted {
                held: FileRegistry::open(root.path().join("counted")),
                writes: AtomicUsize::new(0),
            };
            let run = standing("charge-a");
            let record = |event: &AgentEvent| {
                let owner = Owner::Standing(&run);
                state
                    .ledgers
                    .record(&state, &store, &run.ledger, owner, |ledger| {
                        ledger.event(None, event, unix_now());
                    });
            };
            let began = Instant::now();
            for _ in 0..1_250 {
                record(&text("word"));
                if !every.is_zero() {
                    std::thread::sleep(every);
                }
            }
            record(&done());
            state.ledgers.close_in(&store, &run.ledger);
            let held = store.held.run_ledger(&run.ledger).unwrap().unwrap();
            assert_eq!(told(&held.text()).len(), 5_000);
            let writes = store.writes.load(Ordering::SeqCst);
            (held.lines.len(), writes, began.elapsed())
        };
        let each = LedgerSettings {
            join_bytes: Limit::at(0),
            ..LedgerSettings::default()
        };
        let joined = LedgerSettings::default();
        for (pace, every) in [("at once", 0), ("100 pieces a second", 10)] {
            let every = Duration::from_millis(every);
            let before = measured(&each, every);
            let after = measured(&joined, every);
            println!("{pace}: rows, writes and time {before:?} -> {after:?}");
            assert_eq!(before.0, 1_250);
            // A line and a write for each wait that passed, and the last.
            let most = after.2.as_secs() as usize + 2;
            assert!(after.0 <= most && after.1 <= most, "{before:?} {after:?}");
        }
    }
}
