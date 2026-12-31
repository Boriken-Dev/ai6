//! Each Mission's Run ledger: everything its Runs were asked and answered, in the standard
//! history format (`coqui-acp-history`), kept while the Runs run so a Mission is backed up as
//! it works and a new Run can start from it.
//!
//! One ledger per Mission across its Runs; a line's `_meta` names the Run it belongs to. The
//! store holds the header and the body lines apart: lines are appended, the header is
//! replaced by each write (it carries the redaction mark). Past `[registry.limits.ledgers]
//! ledger_bytes` the oldest turns go, from a turn's start, and the ledger counts how many
//! lines it dropped; past `ledgers`, the ledger written to longest ago goes.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::contexts::run_key;
use super::newer::{self, Kind};
use super::store::{FileRegistry, invalid_data};
use crate::bounds::Limit;
use crate::directorates::section_00::hub::{
    HubEvent, HubFrame, HubHarnessEvent, HubPrompt, HubTurn, HubTurnState,
};
use coqui_acp_history::{Body, Stop, StopReason};

/// How a body line that opens a turn starts, in the format's canonical spelling.
const TURN_START: &str = r#"{"method":"session/prompt""#;

/// Whether a body line opens a turn.
pub(super) fn opens_turn(line: &str) -> bool {
    line.starts_with(TURN_START)
}

/// One Mission's ledger.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct RunLedger {
    /// The Mission, by UID.
    pub mission: String,
    /// Its Operation.
    pub operation: String,
    /// The history header, one JSON line.
    pub header: String,
    /// The body lines kept, in order, none ending in a line feed.
    pub lines: Vec<String>,
    /// How many lines the size bound dropped from the front.
    pub cut: u64,
    /// When it was last written, as Unix seconds.
    pub updated_at: f64,
}

impl RunLedger {
    /// The ledger as a history file: the header, then each line, each ended by a line feed.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = String::with_capacity(
            self.header.len() + 1 + self.lines.iter().map(|line| line.len() + 1).sum::<usize>(),
        );
        text.push_str(&self.header);
        text.push('\n');
        for line in &self.lines {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    /// The ledger as a checked history.
    ///
    /// # Errors
    ///
    /// The format's error when the header or a line is not one it accepts.
    pub fn document(&self) -> Result<coqui_acp_history::Document, coqui_acp_history::HistoryError> {
        let text = self.text();
        coqui_acp_history::Document::from_reader(
            coqui_acp_history::Reader::builder(text.as_bytes()).open()?,
        )
    }
}

/// What a new Run is told of a ledger: the latest compaction summary and the lines after it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerContext {
    /// The latest compaction's summary, when the ledger has one.
    pub summary: Option<String>,
    /// The line of the ledger the context starts at, counting the header as line 1.
    pub first_line: u64,
    /// Whether the ledger ends inside a turn.
    pub mid_turn: bool,
    /// The lines after the summary, in the format's spelling, none ending in a line feed.
    pub lines: Vec<String>,
}

impl RunLedger {
    /// The ledger's current context (`Document::seed`): what a Run that starts from it is given.
    ///
    /// # Errors
    ///
    /// The format's error when the ledger is not a history it accepts.
    pub fn context(&self) -> Result<LedgerContext, coqui_acp_history::HistoryError> {
        let document = self.document()?;
        let seed = document.seed();
        let lines = seed
            .lines
            .iter()
            .map(coqui_acp_history::Line::to_json)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(LedgerContext {
            summary: seed.summary.map(str::to_owned),
            first_line: seed.first_line,
            mid_turn: seed.mid_turn,
            lines,
        })
    }
}

/// The key of the ledger of the standing Run of the charge of `scope`, an Operation's.
#[must_use]
pub fn charge_ledger(scope: &str) -> String {
    standing_ledger(&charge_run_key(scope))
}

/// The key of the ledger of the standing Run whose credentials are kept under `run`. A Mission's key
/// holds only letters, digits, `_`, `.` and `-`, so no Mission's ledger can be named like a charge's.
pub(crate) fn standing_ledger(run: &str) -> String {
    format!("charge:{run}")
}

/// The name the Run and credentials of the charge of `scope` go under: `charge--` and the scope,
/// made safe for a file name.
pub(crate) fn charge_run_key(scope: &str) -> String {
    let safe: String = scope
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("charge--{safe}")
}

/// One page of what a person and a charge said to each other.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConversationPage {
    /// The page's turns, oldest first, as the frames attaching to the Run shows them. A frame's
    /// `seq` is its line in the ledger, counted from 1 with the lines cut from the front.
    pub frames: Vec<HubFrame>,
    /// What the page before this one is asked with; absent when there is none.
    pub before: Option<u64>,
}

/// The `_meta` of a line, for who typed it.
#[derive(Deserialize)]
struct TypedMeta {
    #[serde(rename = "dev.coqui.ai6/from")]
    from: String,
}

/// A line, for who typed it.
#[derive(Deserialize)]
struct TypedLine {
    #[serde(rename = "_meta")]
    meta: TypedMeta,
}

/// The parts of an ACP update this ledger writes that a person is shown.
#[derive(Deserialize)]
#[serde(tag = "sessionUpdate", rename_all = "snake_case")]
enum Shown {
    /// A person's words that reached a turn already under way.
    UserMessageChunk {
        content: ShownText,
    },
    AgentMessageChunk {
        content: ShownText,
    },
    ToolCall {
        title: String,
    },
    #[serde(other)]
    Unshown,
}

#[derive(Deserialize)]
struct ShownText {
    #[serde(default)]
    text: String,
}

fn typed_by(line: &str, person: &str) -> bool {
    opens_turn(line) && from_of(line).is_some_and(|from| from == person)
}

/// Whether `line` is what `person` wrote into a turn already under way.
fn said_into(line: &str, person: &str) -> bool {
    line.contains(r#""user_message_chunk""#) && from_of(line).is_some_and(|from| from == person)
}

fn from_of(line: &str) -> Option<String> {
    serde_json::from_str::<TypedLine>(line)
        .ok()
        .map(|line| line.meta.from)
}

fn moment(at: Option<&str>) -> f64 {
    at.and_then(|at| {
        time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339).ok()
    })
    .map_or(0.0, |at| at.unix_timestamp() as f64)
}

impl RunLedger {
    /// The newest `turns` turns that `person` began or wrote into, before the line `before` when it
    /// is given: what they typed and what was answered. Of a turn they wrote into, that is from
    /// their words on. Nobody else's words are in it.
    ///
    /// # Errors
    ///
    /// The format's error when a line of those turns is not one it accepts.
    pub fn conversation(
        &self,
        person: &str,
        before: Option<u64>,
        turns: Limit,
    ) -> Result<ConversationPage, coqui_acp_history::HistoryError> {
        let end = before.map_or(self.lines.len(), |before| {
            usize::try_from(before.saturating_sub(self.cut + 1))
                .unwrap_or(usize::MAX)
                .min(self.lines.len())
        });
        // Each as (the line its turn opens at, the line it is shown from).
        let mut starts = Vec::new();
        let mut older = false;
        // The first words of `person` in the turn whose lines are being passed.
        let mut joined = None;
        for index in (0..end).rev() {
            let line = &self.lines[index];
            if said_into(line, person) {
                joined = Some(index);
            }
            if !opens_turn(line) {
                continue;
            }
            let from = if typed_by(line, person) {
                Some(index)
            } else {
                joined
            };
            joined = None;
            if let Some(from) = from {
                if !turns.allows(starts.len() + 1) {
                    older = true;
                    break;
                }
                starts.push((index, from));
            }
        }
        starts.reverse();
        let mut page = ConversationPage::default();
        if older {
            // The line past the oldest one's opening, so the next page ends where that turn begins.
            page.before = starts.first().map(|(start, _)| self.line_number(*start));
        }
        for (start, from) in starts {
            let past = (start + 1..self.lines.len())
                .find(|index| opens_turn(&self.lines[*index]))
                .unwrap_or(self.lines.len());
            let turn = Self {
                lines: self.lines[start..past].to_vec(),
                ..self.without_lines()
            };
            for (offset, line) in turn.document()?.lines.into_iter().enumerate() {
                if start + offset < from {
                    continue;
                }
                let at = moment(line.at.as_deref());
                let theirs = line
                    .meta
                    .as_ref()
                    .and_then(|meta| meta.get("dev.coqui.ai6/from"))
                    .and_then(|from| from.as_str())
                    == Some(person);
                for event in shown(line.body, person, theirs) {
                    let mut frame = HubFrame::new(at, event);
                    frame.seq = self.line_number(start + offset);
                    page.frames.push(frame);
                }
            }
        }
        Ok(page)
    }

    fn line_number(&self, index: usize) -> u64 {
        self.cut + index as u64 + 1
    }

    fn without_lines(&self) -> Self {
        Self {
            mission: self.mission.clone(),
            operation: self.operation.clone(),
            header: self.header.clone(),
            lines: Vec::new(),
            cut: self.cut,
            updated_at: self.updated_at,
        }
    }
}

/// What a line of a turn `person` began or wrote into is as attaching shows it; `theirs` when the
/// line says it is their own.
fn shown(body: Body, person: &str, theirs: bool) -> Vec<HubEvent> {
    let turn = |state| {
        HubEvent::Turn(HubTurn {
            state,
            by: person.to_owned(),
        })
    };
    let told = |kind: &str, text: Option<String>, tools: Vec<String>| {
        HubEvent::Event(HubHarnessEvent {
            kind: kind.to_owned(),
            text,
            tools,
        })
    };
    match body {
        Body::Prompt { prompt } => {
            let text = prompt
                .into_iter()
                .filter_map(|block| serde_json::from_value::<ShownText>(block).ok())
                .map(|block| block.text)
                .collect::<Vec<_>>()
                .join("\n");
            vec![
                HubEvent::Prompt(HubPrompt {
                    from: person.to_owned(),
                    text,
                }),
                turn(HubTurnState::Begun),
            ]
        }
        Body::Update { update } => match serde_json::from_value(update) {
            Ok(Shown::UserMessageChunk { content }) if theirs => {
                vec![HubEvent::Prompt(HubPrompt {
                    from: person.to_owned(),
                    text: content.text,
                })]
            }
            Ok(Shown::AgentMessageChunk { content }) => {
                vec![told("text", Some(content.text), Vec::new())]
            }
            Ok(Shown::ToolCall { title }) => vec![told("tool", None, vec![title])],
            _ => Vec::new(),
        },
        Body::TurnEnd { stop, error } => {
            let mut events = Vec::new();
            match stop {
                Stop::Error => events.push(told(
                    "failed",
                    Some(error.unwrap_or_else(|| "The turn failed.".to_owned())),
                    Vec::new(),
                )),
                Stop::Acp(StopReason::Cancelled) => events.push(told(
                    "cancelled",
                    Some("The turn was interrupted.".to_owned()),
                    Vec::new(),
                )),
                _ => {}
            }
            events.push(turn(HubTurnState::Ended));
            events
        }
        _ => Vec::new(),
    }
}

/// What a write adds to a ledger.
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub struct LedgerWrite<'a> {
    /// The Mission, by UID.
    pub mission: &'a str,
    /// Its Operation.
    pub operation: &'a str,
    /// The header as it stands now, one JSON line; it replaces the one before.
    pub header: &'a str,
    /// The lines to append, none holding a line feed.
    pub lines: &'a [String],
    /// When, as Unix seconds.
    pub at: f64,
}

impl<'a> LedgerWrite<'a> {
    /// A write of `lines` to `mission`'s ledger.
    #[must_use]
    pub fn new(
        mission: &'a str,
        operation: &'a str,
        header: &'a str,
        lines: &'a [String],
        at: f64,
    ) -> Self {
        Self {
            mission,
            operation,
            header,
            lines,
            at,
        }
    }

    pub(super) fn validate(&self, line_bytes: Limit) -> io::Result<()> {
        let identity = |value: &str| {
            !value.is_empty() && value.len() <= 256 && !value.contains(char::is_control)
        };
        if !identity(self.mission)
            || !identity(self.operation)
            || self.header.is_empty()
            || self.header.contains('\n')
            || !self.at.is_finite()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a Run ledger write needs a Mission, an Operation, a one-line header and a time",
            ));
        }
        if self
            .lines
            .iter()
            .any(|line| line.is_empty() || line.contains('\n') || !line_bytes.allows(line.len()))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a Run ledger line is empty, spans lines, or is past `[registry.limits.ledgers] \
                 line_bytes`",
            ));
        }
        Ok(())
    }
}

/// Each Mission's Run ledger.
pub trait RunLedgerStore {
    /// Appends `write.lines` to the ledger of `write.mission` (made when it is new) and
    /// replaces its header, then holds it to `[registry.limits.ledgers]`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a write without a Mission, Operation, header or time, or with a line
    /// that is empty, holds a line feed, or is past `line_bytes`; I/O errors otherwise.
    fn append_run_ledger(&self, write: &LedgerWrite<'_>) -> io::Result<()>;

    /// The ledger of `mission`, if any.
    ///
    /// # Errors
    ///
    /// Returns an error when it cannot be read.
    fn run_ledger(&self, mission: &str) -> io::Result<Option<RunLedger>>;
}

/// The index of the first line kept when the lines hold `bytes` and `limit` allows less: the
/// first turn start at or after the lines the bound drops, else the newest turn's start, else
/// nothing is dropped.
pub(super) fn cut_point(lines: &[String], limit: Limit) -> usize {
    let mut bytes: usize = lines.iter().map(|line| line.len() + 1).sum();
    if limit.allows(bytes) {
        return 0;
    }
    let mut drop = 0;
    while drop < lines.len() && !limit.allows(bytes) {
        bytes -= lines[drop].len() + 1;
        drop += 1;
    }
    let starts = |index: usize| opens_turn(&lines[index]);
    (drop..lines.len())
        .find(|index| starts(*index))
        .or_else(|| (0..lines.len()).rev().find(|index| starts(*index)))
        .unwrap_or(0)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LedgerMeta {
    mission: String,
    operation: String,
    header: String,
    updated_at: f64,
    cut: u64,
}

impl FileRegistry {
    fn ledgers_root(&self) -> PathBuf {
        self.root().join("ledgers")
    }

    fn ledger_metas(&self) -> io::Result<Vec<(PathBuf, LedgerMeta)>> {
        let entries = match fs::read_dir(self.ledgers_root()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut found = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            if let Some(meta) = newer::listed(Kind::Ledger, &path, |bytes| {
                Ok(newer::read::<LedgerMeta>(
                    Kind::Ledger,
                    &newer::key_of(&path),
                    bytes,
                )?)
            }) {
                found.push((path, meta));
            }
        }
        Ok(found)
    }
}

fn read_lines(path: &std::path::Path) -> io::Result<Vec<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            Err(invalid_data("a Run ledger is not UTF-8"))
        }
        Err(error) => Err(error),
    }
}

impl FileRegistry {
    /// Removes the Run ledger of `mission`, under the lock the caller holds. Returns whether
    /// one was there and how many lines it held.
    pub(super) fn purge_ledger_locked(&self, mission: &str) -> io::Result<(bool, u64)> {
        let record = self
            .ledgers_root()
            .join(format!("{}.json", run_key(mission)));
        let lines_path = record.with_extension("jsonl");
        let lines = read_lines(&lines_path)?.len() as u64;
        super::store::remove_existing(&lines_path)?;
        Ok((super::store::remove_existing(&record)?, lines))
    }
}

impl RunLedgerStore for FileRegistry {
    fn append_run_ledger(&self, write: &LedgerWrite<'_>) -> io::Result<()> {
        let limits = self.current_limits().ledgers.clone();
        write.validate(limits.line_bytes)?;
        let root = self.ledgers_root();
        let record = root.join(format!("{}.json", run_key(write.mission)));
        let lines_path = record.with_extension("jsonl");
        let _lock = self.lock()?;
        fs::create_dir_all(&root)?;
        let mut cut = match fs::read(&record) {
            Ok(bytes) => {
                newer::read::<LedgerMeta>(Kind::Ledger, &newer::key_of(&record), &bytes)
                    .map_err(|error| invalid_data(format!("invalid Run ledger: {error}")))?
                    .cut
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error),
        };
        if !write.lines.is_empty() {
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&lines_path)?;
            let mut block = String::new();
            for line in write.lines {
                block.push_str(line);
                block.push('\n');
            }
            file.write_all(block.as_bytes())?;
        }
        let lines = read_lines(&lines_path)?;
        let first = cut_point(&lines, limits.ledger_bytes);
        if first > 0 {
            let mut kept = String::new();
            for line in &lines[first..] {
                kept.push_str(line);
                kept.push('\n');
            }
            self.write_atomic(&lines_path, kept.as_bytes())?;
            cut += first as u64;
        }
        let meta = LedgerMeta {
            mission: write.mission.to_owned(),
            operation: write.operation.to_owned(),
            header: write.header.to_owned(),
            updated_at: write.at,
            cut,
        };
        self.write_atomic(
            &record,
            &serde_json::to_vec(&meta).map_err(io::Error::other)?,
        )?;
        let mut metas = self.ledger_metas()?;
        let excess = metas.len().saturating_sub(limits.ledgers.or_max());
        if excess > 0 {
            metas.sort_by(|a, b| a.1.updated_at.total_cmp(&b.1.updated_at));
            for (path, _) in metas.into_iter().take(excess) {
                let _ = fs::remove_file(path.with_extension("jsonl"));
                let _ = fs::remove_file(&path);
            }
        }
        Ok(())
    }

    fn run_ledger(&self, mission: &str) -> io::Result<Option<RunLedger>> {
        let record = self
            .ledgers_root()
            .join(format!("{}.json", run_key(mission)));
        let bytes = match fs::read(&record) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let meta: LedgerMeta = newer::read(Kind::Ledger, &newer::key_of(&record), &bytes)
            .map_err(|error| invalid_data(format!("invalid Run ledger: {error}")))?;
        if meta.mission != mission {
            return Ok(None);
        }
        Ok(Some(RunLedger {
            mission: meta.mission,
            operation: meta.operation,
            header: meta.header,
            lines: read_lines(&record.with_extension("jsonl"))?,
            cut: meta.cut,
            updated_at: meta.updated_at,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::limits::RegistryLimits;
    use crate::directorates::registry::suite::{Store, backend_tests};

    backend_tests!(
        a_ledger_grows_by_appends_and_keeps_its_latest_header,
        a_ledger_past_its_bound_drops_whole_turns_from_the_front,
        the_ledger_written_to_longest_ago_goes_past_the_bound,
        a_ledger_write_without_its_parts_is_refused,
        a_ledger_is_cut_where_the_rule_says_after_every_write,
        a_conversation_is_one_persons_turns_page_by_page,
    );

    const HEADER: &str = r#"{"format":"coqui-acp-history","version":1,"id":"5f0f6d6e-3f3c-4f1a-8a52-1c1e6f0b9a77","origin":{"harness":"ai6"}}"#;

    fn prompt(text: &str) -> String {
        format!(
            r#"{{"method":"session/prompt","params":{{"prompt":[{{"text":"{text}","type":"text"}}]}}}}"#
        )
    }

    fn said(text: &str) -> String {
        format!(
            r#"{{"method":"session/update","params":{{"update":{{"content":{{"text":"{text}","type":"text"}},"sessionUpdate":"agent_message_chunk"}}}}}}"#
        )
    }

    const END: &str = r#"{"method":"history/turn_end","params":{"stopReason":"end_turn"}}"#;

    fn write<'a>(
        mission: &'a str,
        header: &'a str,
        lines: &'a [String],
        at: f64,
    ) -> LedgerWrite<'a> {
        LedgerWrite::new(mission, "G", header, lines, at)
    }

    fn a_ledger_grows_by_appends_and_keeps_its_latest_header(store: &dyn Store) {
        let registry = store.handle();
        assert!(registry.run_ledger("m-1").unwrap().is_none());
        let first = [prompt("a"), said("b")];
        registry
            .append_run_ledger(&write("m-1", HEADER, &first, 1.0))
            .unwrap();
        let second = [END.to_owned(), prompt("c")];
        let marked = HEADER.replace(r#""ai6"}"#, r#""ai6"},"redacted":{"replaced":1}"#);
        registry
            .append_run_ledger(&write("m-1", &marked, &second, 2.0))
            .unwrap();
        let read = store.handle().run_ledger("m-1").unwrap().unwrap();
        assert_eq!(read.header, marked);
        assert_eq!(
            read.lines,
            [first.as_slice(), second.as_slice()].concat(),
            "in the order written"
        );
        assert_eq!(
            (read.cut, read.operation.as_str(), read.updated_at),
            (0, "G", 2.0)
        );
        assert!(read.text().starts_with(&format!("{marked}\n")));
        assert!(store.handle().run_ledger("m-2").unwrap().is_none());
    }

    fn typed(person: &str, text: &str) -> String {
        let line = prompt(text);
        format!(
            r#"{},"_meta":{{"dev.coqui.ai6/from":"{person}"}}}}"#,
            &line[..line.len() - 1]
        )
    }

    fn words(page: &ConversationPage) -> Vec<String> {
        page.frames
            .iter()
            .filter_map(|frame| match &frame.event {
                HubEvent::Prompt(prompt) => Some(format!("{}: {}", prompt.from, prompt.text)),
                HubEvent::Event(event) => event.text.clone(),
                _ => None,
            })
            .collect()
    }

    fn a_conversation_is_one_persons_turns_page_by_page(store: &dyn Store) {
        assert_eq!(charge_ledger("operation:G"), "charge:charge--operation-G");
        let registry = store.handle();
        let key = charge_ledger("operation:G");
        let mut lines = Vec::new();
        for (who, question) in [("ana", "one"), ("bo", "two"), ("ana", "three")] {
            lines.push(typed(who, question));
            lines.push(said(&format!("answer to {question}")));
            lines.push(END.to_owned());
        }
        // A wake of the Station's names nobody.
        lines.extend([prompt("a timer"), said("nothing new"), END.to_owned()]);
        registry
            .append_run_ledger(&write(&key, HEADER, &lines, 1.0))
            .unwrap();
        let ledger = store.handle().run_ledger(&key).unwrap().unwrap();

        let newest = ledger.conversation("ana", None, Limit::at(1)).unwrap();
        assert_eq!(words(&newest), ["ana: three", "answer to three"]);
        assert_eq!(newest.before, Some(7), "the line its first turn begins at");
        assert_eq!(newest.frames[0].seq, 7);
        let older = ledger
            .conversation("ana", newest.before, Limit::at(1))
            .unwrap();
        assert_eq!(words(&older), ["ana: one", "answer to one"]);
        assert_eq!(older.before, None);
        let kinds: Vec<&str> = older.frames.iter().map(HubFrame::kind).collect();
        assert_eq!(kinds, ["prompt", "turn", "event", "turn"]);

        assert_eq!(
            words(&ledger.conversation("bo", None, Limit::at(20)).unwrap()),
            ["bo: two", "answer to two"]
        );
        for nobody in ["eve", "station", ""] {
            assert!(
                ledger
                    .conversation(nobody, None, Limit::at(20))
                    .unwrap()
                    .frames
                    .is_empty()
            );
        }
    }

    fn a_ledger_past_its_bound_drops_whole_turns_from_the_front(store: &dyn Store) {
        let mut limits = RegistryLimits::default();
        limits.ledgers.ledger_bytes = Limit::at(600);
        let registry = store.handle_with(limits);
        for turn in 0..8 {
            let lines = [
                prompt(&format!("question {turn}")),
                said("an answer"),
                END.to_owned(),
            ];
            registry
                .append_run_ledger(&write("m-1", HEADER, &lines, f64::from(turn)))
                .unwrap();
        }
        let read = registry.run_ledger("m-1").unwrap().unwrap();
        assert!(read.lines[0].starts_with(TURN_START), "{:?}", read.lines[0]);
        assert!(read.lines.iter().map(|l| l.len() + 1).sum::<usize>() <= 600);
        assert!(read.lines.last().unwrap() == END);
        assert!(
            read.cut > 0 && read.cut % 3 == 0,
            "whole turns: {}",
            read.cut
        );
        assert_eq!(read.cut as usize + read.lines.len(), 24);
        // What is left is a history the format accepts.
        read.document().unwrap();
    }

    fn the_ledger_written_to_longest_ago_goes_past_the_bound(store: &dyn Store) {
        let mut limits = RegistryLimits::default();
        limits.ledgers.ledgers = Limit::at(2);
        let registry = store.handle_with(limits);
        for (mission, at) in [("m-1", 1.0), ("m-2", 2.0), ("m-3", 3.0)] {
            registry
                .append_run_ledger(&write(mission, HEADER, &[prompt("q")], at))
                .unwrap();
        }
        assert!(registry.run_ledger("m-1").unwrap().is_none());
        assert!(registry.run_ledger("m-2").unwrap().is_some());
        assert!(registry.run_ledger("m-3").unwrap().is_some());
    }

    /// Writes of many shapes against the rule itself, applied here to all that was written.
    fn a_ledger_is_cut_where_the_rule_says_after_every_write(store: &dyn Store) {
        let mut limits = RegistryLimits::default();
        limits.ledgers.ledger_bytes = Limit::at(900);
        let registry = store.handle_with(limits);
        let (mut held, mut cut) = (Vec::<String>::new(), 0);
        for n in 0..60_usize {
            // Turns of one line to six, some longer than the bound, and a write in a turn's middle.
            let mut lines: Vec<String> = (0..n * 7 % 6)
                .map(|step| said(&"é".repeat(n * 13 % 47 + step)))
                .collect();
            if n % 11 == 5 {
                lines.push(said(&"x".repeat(950)));
            }
            if n % 3 != 1 {
                lines.insert(lines.len() / 2, prompt(&format!("turn {n}")));
            }
            registry
                .append_run_ledger(&write("m-1", HEADER, &lines, n as f64 + 1.0))
                .unwrap();
            held.extend(lines);
            let first = cut_point(&held, Limit::at(900));
            held.drain(..first);
            cut += first as u64;
            let read = registry.run_ledger("m-1").unwrap().unwrap();
            assert_eq!((read.cut, &read.lines), (cut, &held), "write {n}");
        }
        assert!(cut > 60);
    }

    fn a_ledger_write_without_its_parts_is_refused(store: &dyn Store) {
        let registry = store.handle();
        let refused = |write: LedgerWrite<'_>| {
            assert_eq!(
                registry.append_run_ledger(&write).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        };
        refused(LedgerWrite::new("", "G", HEADER, &[], 1.0));
        refused(LedgerWrite::new("m", "G", "", &[], 1.0));
        refused(LedgerWrite::new(
            "m",
            "G",
            HEADER,
            &["a\nb".to_owned()],
            1.0,
        ));
        refused(LedgerWrite::new("m", "G", HEADER, &[String::new()], 1.0));
        let mut limits = RegistryLimits::default();
        limits.ledgers.line_bytes = Limit::at(10);
        let small = store.handle_with(limits);
        assert!(
            small
                .append_run_ledger(&LedgerWrite::new("m", "G", HEADER, &[prompt("long")], 1.0))
                .is_err()
        );
        assert!(registry.run_ledger("m").unwrap().is_none());
    }

    #[test]
    fn a_cut_keeps_the_newest_turn_whole_when_it_alone_is_over_the_bound() {
        let lines = vec![prompt("q"), said(&"x".repeat(300)), END.to_owned()];
        assert_eq!(cut_point(&lines, Limit::at(50)), 0);
        let two = [
            lines.clone(),
            vec![prompt("r"), said(&"y".repeat(300)), END.to_owned()],
        ]
        .concat();
        assert_eq!(cut_point(&two, Limit::at(50)), 3);
        assert_eq!(cut_point(&two, Limit::UNBOUNDED), 0);
    }
}
