//! Charge records: each charge's standing Run, the Station that runs it, and what it has done.
//!
//! A charge is not a Mission, so its Run is recorded here and never among the Run records:
//! this record names the charge's scope (`m`, `operation:<codename>`, `station:<id>`) where a
//! Mission's Run record names the Mission. It keeps the Run the charge resumes,
//! its logbook (what a fresh Run is handed when the old one cannot be resumed), when it last
//! woke and when each turn of the last hour began, what it has been told of, and the controls
//! people asked for.
//!
//! The Station running a charge holds its lease as a Station holds a Run's: it claims the
//! record, renews it, and presents its fencing token with every write. A lease that lapses lets
//! another Station take the charge over with a higher token, so the one that went dark cannot
//! write after it. Leases lapse on the Registry's clock (the database's for SQL).

use std::fmt;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use guatiao::{FromValue, Schema, ToValue};
use serde::{Deserialize, Serialize};

use super::control_note::{ControlNote, ResourceNote};
use super::runs::RanOn;
use super::store::{FileRegistry, hex_digest, invalid_data, unix_time, validate_station_id};
use crate::bounds::Limit;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::medical::usage::{UsageTotals, utc_day};

const KIB: u64 = 1024;
const MIB: u64 = 1024 * 1024;

/// The window a charge's turns are counted over, in seconds.
pub const TURN_WINDOW_SECS: f64 = 3_600.0;

/// `[registry.limits.charges]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct ChargeLimits {
    /// Charge records the Registry keeps.
    #[schema(title = "Charge records")]
    #[map(default = ChargeLimits::default().records)]
    #[builder(rank = "descending")]
    pub records: Limit,
    /// Bytes of one charge's record.
    #[schema(title = "Largest charge record", format = "bytes")]
    #[map(default = ChargeLimits::default().record_bytes)]
    #[builder(rank = "descending")]
    pub record_bytes: Limit,
    /// Logbook entries kept per charge, and handed to a fresh Run; past it the oldest go.
    #[schema(title = "Logbook entries per charge")]
    #[map(default = ChargeLimits::default().logbook)]
    #[builder(rank = "descending")]
    pub logbook: Limit,
    /// Bytes of one logbook entry's text, or of a control's note; a longer entry is cut.
    #[schema(title = "Longest logbook entry", format = "bytes")]
    #[map(default = ChargeLimits::default().entry_bytes)]
    #[builder(rank = "descending")]
    pub entry_bytes: Limit,
    /// Events a charge remembers being told of, so it is not told twice; past it the oldest go.
    #[schema(title = "Events remembered per charge")]
    #[map(default = ChargeLimits::default().seen)]
    #[builder(rank = "descending")]
    pub seen: Limit,
    /// Controls waiting for a charge's Station; past it a control is refused.
    #[schema(title = "Controls waiting per charge")]
    #[map(default = ChargeLimits::default().controls)]
    #[builder(rank = "descending")]
    pub controls: Limit,
    /// Bytes of one message a person sends a charge, kept until its turn; past it the message is
    /// refused.
    #[schema(title = "Longest message to a charge", format = "bytes")]
    #[map(default = ChargeLimits::default().message_bytes)]
    #[builder(rank = "descending")]
    pub message_bytes: Limit,
    /// Days, in UTC, a charge's record keeps what its turns took; past it the oldest go.
    #[schema(title = "Days of a charge's spending")]
    #[map(default = ChargeLimits::default().spent_days)]
    #[builder(rank = "descending")]
    pub spent_days: Limit,
}

impl Default for ChargeLimits {
    fn default() -> Self {
        Self {
            records: Limit::at(1_024),
            record_bytes: Limit::at(MIB),
            logbook: Limit::at(100),
            entry_bytes: Limit::at(2 * KIB),
            seen: Limit::at(1_024),
            controls: Limit::at(32),
            message_bytes: Limit::at(16 * KIB),
            spent_days: Limit::at(31),
        }
    }
}

/// One line of a charge's logbook.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeLogEntry {
    /// When it was written, as Unix seconds.
    pub at: f64,
    /// What it records: `turn`, `turn-refused` (a wake whose turn did not run), `started`,
    /// `resumed`, `fresh`, `quota`, `station`, `agent`, `triage` (a wake the
    /// triage Agent took first).
    pub kind: String,
    /// What happened, in a line or a few. A turn's quotes what the charge said, which may quote
    /// untrusted input.
    pub text: String,
    /// The Agent that took the turn the entry records, when it records one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The person whose message the turn the entry records answered, when a person began it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
}

impl ChargeLogEntry {
    /// An entry of `kind` saying `text`, written at `at`.
    pub fn new(kind: impl Into<String>, text: impl Into<String>, at: f64) -> Self {
        Self {
            at,
            kind: kind.into(),
            text: text.into(),
            agent: None,
            person: None,
        }
    }

    /// The entry as the turn of `agent`.
    #[must_use]
    pub fn by(mut self, agent: impl Into<String>) -> Self {
        self.agent = Some(agent.into());
        self
    }

    /// The entry as the turn that answered `person`.
    #[must_use]
    pub fn answering(mut self, person: impl Into<String>) -> Self {
        self.person = Some(person.into());
        self
    }
}

/// A person's request that a charge wake, waiting for the Station that runs it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeControl {
    /// A time-ordered unique ID.
    pub id: String,
    /// Who asked, as Universal Exports or the operator named them.
    pub by: String,
    /// What it carries: a person's words the charge is given with the wake, if any, or a request
    /// or answer of the resource tools.
    #[serde(default, skip_serializing_if = "ControlNote::is_empty")]
    pub note: ControlNote,
    /// When they asked, as Unix seconds.
    pub at: f64,
    /// Whether it asks the charge's Station to end its standing Run and start the next turn fresh
    /// with the logbook, rather than only to wake it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub restart: bool,
    /// Whether `note` is a message the person sends the charge: a turn of its own that answers them,
    /// and not a note told with a wake. Its text is let go of once that turn ended.
    #[serde(default, skip_serializing_if = "is_false")]
    pub message: bool,
    /// When a Station took it and began the turn it asked for, as Unix seconds; written in the
    /// same write that records the turn as running. Absent while it waits. A build from before this
    /// field refuses a record that holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<f64>,
    /// The Station that took it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_by: Option<String>,
    /// When the turn it started began, as Unix seconds: the entry of `turns` that counts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_at: Option<f64>,
    /// The Run the turn took, once it ended and the harness had issued one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// When the turn it first started began, as Unix seconds, if the Station stopped before that
    /// turn ended: the control then waited again, once. A second turn that never ends is its last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_turn_at: Option<f64>,
}

impl ChargeControl {
    /// Whether a Station took it and began its turn.
    pub fn is_taken(&self) -> bool {
        self.taken_at.is_some()
    }

    fn wait_again(&mut self) {
        self.taken_at = None;
        self.taken_by = None;
        self.turn_at = None;
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// What a person's wake of a charge came to.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum ChargeWake {
    /// The wake waits for the Station that runs the charge, which takes it at its next check-in.
    Requested(ChargeControl),
    /// A wake without a note already waits, so none was added: it will run one turn.
    Pending(ChargeControl),
    /// A turn is running under a live lease, so no wake was added: it would start a second turn.
    Running {
        /// When the turn began, as Unix seconds.
        since: f64,
    },
}

/// One charge as the Registry keeps it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeRecord {
    /// What the charge keeps: `m`, `operation:<codename>` or `station:<id>`.
    pub scope: String,
    /// The Agent that keeps it, as its table named it when its Station last claimed it.
    pub agent: String,
    /// The Station that holds its lease and runs its Run.
    pub station: String,
    /// The fencing token of the current lease; it only grows.
    pub fence: u64,
    /// When the holder's lease lapses, as Unix seconds.
    pub lease_expires: f64,
    /// When the record was made, as Unix seconds.
    pub opened_at: f64,
    /// The Run the charge resumes, once a harness has issued one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    /// The handler that issued it: another handler cannot resume it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler: Option<String>,
    /// When it last woke, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_wake: Option<f64>,
    /// When its next timer wake is due, as Unix seconds: its last wake (else its claim) and the
    /// interval its area's state sets. Absent when the interval is `none`. Written by its Station
    /// at each turn end and each look, so a reader needs no Station to say when it should wake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_wake: Option<f64>,
    /// Tokens its conversation held at its last turn: the prompt that turn took in, cached or not.
    /// An upper bound for a turn of several requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// When each of its turns in the last hour began, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turns: Vec<f64>,
    /// What it did, oldest first and bounded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logbook: Vec<ChargeLogEntry>,
    /// The events it has been told of, by key, oldest first and bounded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen: Vec<String>,
    /// Controls waiting for its Station, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<ChargeControl>,
    /// The controls its Station took, newest last and bounded: each says when it was taken and the
    /// turn it started, so a person who asked sees what came of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken: Vec<ChargeControl>,
    /// Turns in a row that ended failed or took no harness; a turn that ends well, or an
    /// operator's acknowledgement, makes it `0`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failed_turns: u32,
    /// How its failed turns in a row ended, kept while `failed_turns` counts any: what the last
    /// one said, when the charge may be woken again, and whether none of its tools answered. A
    /// Station that takes the record up reads the wait and the reason from it, so a restart keeps
    /// the charge degraded and backing off. Absent when none failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing: Option<ChargeFailing>,
    /// When the turn under way began, as Unix seconds; absent between turns. Its Station writes
    /// it as the turn starts and clears it as the turn ends, so a reader trusts it only while the
    /// lease is live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_since: Option<f64>,
    /// The triage Agent's own Run and turns, when the charge has one.
    #[serde(default, skip_serializing_if = "ChargeTriage::is_blank")]
    pub triage: ChargeTriage,
    /// The approvals a person signed in its Operation that no step has taken up, with the wakes
    /// that passed each by; kept here so a restart or a failover does not forget the count.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals: Vec<ChargeApproval>,
    /// The roster revision and route the Run that took its last turn was started on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_on: Option<RanOn>,
    /// The timer turns in a row that found its own notices as they were, which its timer waits
    /// longer for; kept here so a restart or a failover goes on from the wait it stood at. Absent
    /// when its last turn was given none, or anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notices_unchanged: Option<NoticesUnchanged>,
    /// What its turns and its triage Agent's took, a UTC day each, oldest first and bounded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spent: Vec<ChargeDay>,
}

/// What a charge's turns took on one UTC day.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeDay {
    /// The day, `YYYY-MM-DD`.
    pub day: String,
    /// What its turns took that day.
    pub spent: UsageTotals,
}

impl ChargeDay {
    /// `spent` on `day`.
    pub fn new(day: impl Into<String>, spent: UsageTotals) -> Self {
        Self {
            day: day.into(),
            spent,
        }
    }
}

/// What the timer turns of a charge found of the notices it holds.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticesUnchanged {
    /// The digest of the notices the last timer turn was given and how what they name stood.
    pub digest: String,
    /// The timer turns in a row, after the first, that were given the same.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turns: u32,
}

impl NoticesUnchanged {
    /// The notices of `digest`, found unchanged by `turns` timer turns after the first.
    pub fn new(digest: impl Into<String>, turns: u32) -> Self {
        Self {
            digest: digest.into(),
            turns,
        }
    }
}

/// A decided approval that no step has taken up yet, and what its charge has done about it.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeApproval {
    /// The approval request's ID.
    pub request: String,
    /// The Mission it is for.
    pub mission: String,
    /// The charge's turns that offered it and left it unused.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wakes: u32,
    /// When it lapses, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    /// Whether the charge answered it with `approval_not_enacted`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub answered: bool,
    /// Whether a person has been told that the charge passed it by.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reported: bool,
}

/// What a charge's run of failed turns left, beside the count ([`ChargeRecord::failed_turns`]).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeFailing {
    /// How the last failed turn ended, in words.
    pub reason: String,
    /// When the charge may be woken again, as Unix seconds; `0` when it may be at once.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub retry_after: f64,
    /// Whether the failed turns ended with none of the charge's tools answering a call: a turn
    /// that ends well while its tools are unproven does not end the run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tools_unanswered: bool,
}

impl ChargeFailing {
    /// A failure that ended `reason`, with no wait and its tools answering.
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            retry_after: 0.0,
            tools_unanswered: false,
        }
    }

    /// The charge may be woken again at `at`, as Unix seconds.
    #[must_use]
    pub fn retry_after(mut self, at: f64) -> Self {
        self.retry_after = at;
        self
    }

    /// Whether none of the charge's tools answered a call in the failed turns.
    #[must_use]
    pub fn tools_unanswered(mut self, unanswered: bool) -> Self {
        self.tools_unanswered = unanswered;
        self
    }
}

fn is_zero_f64(value: &f64) -> bool {
    *value == 0.0
}

/// What the Registry keeps of a charge's triage Agent: its Run, beside the charge's own.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChargeTriage {
    /// The Agent whose Run this is; another Agent's Run is not resumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The Run it resumes, once a harness has issued one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    /// The handler that issued it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler: Option<String>,
    /// Tokens its conversation held at its last turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// When each of its turns in the last hour began, oldest first; counted apart from the
    /// charge's own [`ChargeRecord::turns`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turns: Vec<f64>,
}

impl ChargeTriage {
    fn is_blank(&self) -> bool {
        *self == Self::default()
    }
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

impl ChargeRecord {
    /// The turns it began after `since` (Unix seconds).
    pub fn turns_since(&self, since: f64) -> usize {
        self.turns.iter().filter(|at| **at > since).count()
    }

    /// The triage Agent's turns it began after `since` (Unix seconds).
    pub fn triage_turns_since(&self, since: f64) -> usize {
        self.triage.turns.iter().filter(|at| **at > since).count()
    }
}

/// What the holder of a charge writes to its record.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChargeUpdate {
    /// The Run and the handler that issued it; `Some(None)` forgets both.
    pub run: Option<Option<(String, String)>>,
    /// When it woke.
    pub last_wake: Option<f64>,
    /// When its next timer wake is due; `Some(None)` says none is.
    pub next_wake: Option<Option<f64>>,
    /// When a turn began: counted towards its hour.
    pub turn_at: Option<f64>,
    /// The size of its conversation after the turn, in tokens.
    pub context_tokens: Option<u64>,
    /// Lines for its logbook.
    pub log: Vec<ChargeLogEntry>,
    /// What it has been told of now, replacing what it had.
    pub seen: Option<Vec<String>>,
    /// The controls its Station took, by ID.
    pub taken_controls: Vec<String>,
    /// The controls whose turn began with this write, by ID; with `running_since` it marks each
    /// taken and started at once.
    pub started_controls: Vec<String>,
    /// The controls a turn that did not run was to answer, by ID: they wait again.
    pub untaken_controls: Vec<String>,
    /// Whether the turn that ended failed (or took no harness): counted, or with `false` reset.
    /// A turn's end also clears [`ChargeRecord::running_since`].
    pub turn_failed: Option<bool>,
    /// How a failed turn ended, kept with `turn_failed: Some(true)`; a turn that ends well drops it.
    pub failure: Option<ChargeFailing>,
    /// When a turn began running, as Unix seconds.
    pub running_since: Option<f64>,
    /// Clears [`ChargeRecord::running_since`] without a turn having ended: a Station that finds
    /// it set with no turn under way.
    pub idle: bool,
    /// The triage Agent, the handler that issued its Run and the Run.
    pub triage_run: Option<(String, String, String)>,
    /// When a triage turn began: counted towards the triage Agent's hour.
    pub triage_turn_at: Option<f64>,
    /// The size of the triage conversation after the turn, in tokens.
    pub triage_context_tokens: Option<u64>,
    /// The approvals standing, replacing what the record had.
    pub approvals: Option<Vec<ChargeApproval>>,
    /// What the Run that took the turn was started on.
    pub ran_on: Option<RanOn>,
    /// What its timer turns found of its own notices; `Some(None)` forgets it.
    pub notices_unchanged: Option<Option<NoticesUnchanged>>,
    /// What its turns took since the last write, added to the day of this one.
    pub spent: UsageTotals,
}

impl ChargeUpdate {
    /// Records what its timer turns found of its own notices, or with `None` forgets it.
    #[must_use]
    pub fn notices_unchanged(mut self, found: Option<NoticesUnchanged>) -> Self {
        self.notices_unchanged = Some(found);
        self
    }

    /// Records the approvals standing and what has passed each by.
    #[must_use]
    pub fn approvals(mut self, approvals: Vec<ChargeApproval>) -> Self {
        self.approvals = Some(approvals);
        self
    }

    /// Records what the Run that took the turn was started on.
    #[must_use]
    pub fn ran_on(mut self, ran_on: RanOn) -> Self {
        self.ran_on = Some(ran_on);
        self
    }

    /// Records the Run `run`, issued by `handler`.
    #[must_use]
    pub fn run(mut self, handler: impl Into<String>, run: impl Into<String>) -> Self {
        self.run = Some(Some((handler.into(), run.into())));
        self
    }

    /// Forgets the Run.
    #[must_use]
    pub fn forget_run(mut self) -> Self {
        self.run = Some(None);
        self
    }

    /// Records a wake at `at`, and with `turn` a turn begun then.
    #[must_use]
    pub fn woke(mut self, at: f64, turn: bool) -> Self {
        self.last_wake = Some(at);
        if turn {
            self.turn_at = Some(at);
        }
        self
    }

    /// Records when its next timer wake is due, `None` for never.
    #[must_use]
    pub fn next_wake(mut self, due: Option<f64>) -> Self {
        self.next_wake = Some(due);
        self
    }

    /// Adds a line to the logbook.
    #[must_use]
    pub fn log(mut self, entry: ChargeLogEntry) -> Self {
        self.log.push(entry);
        self
    }

    /// Replaces what it has been told of.
    #[must_use]
    pub fn seen(mut self, seen: Vec<String>) -> Self {
        self.seen = Some(seen);
        self
    }

    /// Records how the failed turn ended, for [`ChargeRecord::failing`].
    #[must_use]
    pub fn turn_failure(mut self, failure: ChargeFailing) -> Self {
        self.failure = Some(failure);
        self
    }

    /// Records that a turn ended, `failed` or not, for the run of failures it counts.
    #[must_use]
    pub fn turn_ended(mut self, failed: bool) -> Self {
        self.turn_failed = Some(failed);
        self
    }

    /// Records the triage Run `run` of `agent`, issued by `handler`.
    #[must_use]
    pub fn triage_run(
        mut self,
        agent: impl Into<String>,
        handler: impl Into<String>,
        run: impl Into<String>,
    ) -> Self {
        self.triage_run = Some((agent.into(), handler.into(), run.into()));
        self
    }

    /// Records a triage turn begun at `at`, which counts against the triage Agent's hour.
    #[must_use]
    pub fn triage_turn(mut self, at: f64) -> Self {
        self.triage_turn_at = Some(at);
        self
    }

    /// Records that a turn began running at `at`.
    #[must_use]
    pub fn running(mut self, at: f64) -> Self {
        self.running_since = Some(at);
        self
    }

    /// Clears the turn under way, which a Station that restarted may have left recorded.
    #[must_use]
    pub fn idle(mut self) -> Self {
        self.idle = true;
        self
    }

    /// Returns the controls `ids` to waiting: the turn that took them ran no harness.
    #[must_use]
    pub fn not_taken(mut self, ids: Vec<String>) -> Self {
        self.untaken_controls = ids;
        self
    }

    /// Records that a turn began running at `at` for the controls `ids`, taking them in the same
    /// write.
    #[must_use]
    pub fn started(mut self, at: f64, ids: Vec<String>) -> Self {
        self.running_since = Some(at);
        self.started_controls = ids;
        self
    }

    /// Removes the controls taken, by ID.
    #[must_use]
    pub fn took_controls(mut self, ids: Vec<String>) -> Self {
        self.taken_controls = ids;
        self
    }
}

/// Why a charge record was not claimed or written.
#[derive(Debug)]
#[non_exhaustive]
pub enum ChargeError {
    /// There is no record of that charge.
    NotFound,
    /// Another Station holds a live lease on it.
    HeldBy(String),
    /// The writer no longer holds the lease it presents.
    Stale,
    /// The record or the request is invalid, or the Registry failed.
    Io(io::Error),
}

impl fmt::Display for ChargeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("no such charge"),
            Self::HeldBy(station) => write!(formatter, "the charge is held by Station {station:?}"),
            Self::Stale => formatter.write_str("the charge's lease is held by another"),
            Self::Io(error) => write!(formatter, "charge record: {error}"),
        }
    }
}

impl std::error::Error for ChargeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ChargeError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Charge records and their leases.
pub trait ChargeStore {
    /// Takes the lease on the charge of `scope` for `station` until `ttl` from now, making its
    /// record when there is none, or renews it when `station` holds it already. A lapsed lease of
    /// another Station is taken over with a higher fencing token, which the logbook records. A
    /// record whose Agent is not `agent` takes `agent` and forgets its Run, which
    /// was another Agent's.
    ///
    /// # Errors
    ///
    /// `HeldBy` while another Station's lease is live; `Io` for an invalid scope, Agent or
    /// Station, too many records, or a Registry failure.
    fn claim_charge(
        &self,
        scope: &str,
        agent: &str,
        station: &str,
        ttl: Duration,
    ) -> Result<ChargeRecord, ChargeError>;

    /// Applies `update` to the charge of `scope` if `station` still holds it with `fence`, and
    /// with `renew` extends its lease that far from now.
    ///
    /// # Errors
    ///
    /// `NotFound`; `Stale` when another Station took it or `fence` is not the current token;
    /// `Io` for a record out of bounds or a Registry failure.
    fn update_charge(
        &self,
        scope: &str,
        station: &str,
        fence: u64,
        renew: Option<Duration>,
        update: ChargeUpdate,
    ) -> Result<ChargeRecord, ChargeError>;

    /// Asks the charge of `scope` to wake, for `by`, with `note`; its Station gives the note to the
    /// charge with the wake. It needs no lease: a person's word, not a holder's write.
    ///
    /// # Errors
    ///
    /// `NotFound` when the charge has never been claimed; `Io` for an empty or invalid `by`, a
    /// note over its bound, too many controls waiting, or a Registry failure.
    fn request_charge_wake(
        &self,
        scope: &str,
        by: &str,
        note: &str,
    ) -> Result<ChargeControl, ChargeError>;

    /// Keeps `text`, a message `by` sends the charge of `scope`, for the Station that runs it now or
    /// next, which takes it as a turn of its own. It needs no lease.
    ///
    /// # Errors
    ///
    /// As [`request_charge_wake`](Self::request_charge_wake), for what the resource tools of one
    /// charge leave another.
    ///
    /// # Errors
    ///
    /// As `request_charge_wake`.
    fn leave_resource_note(
        &self,
        scope: &str,
        by: &str,
        note: ResourceNote,
    ) -> Result<ChargeControl, ChargeError>;

    /// As `request_charge_wake`, for a message past `[registry.limits.charges] message_bytes`.
    fn send_charge_message(
        &self,
        scope: &str,
        by: &str,
        text: &str,
    ) -> Result<ChargeControl, ChargeError>;

    /// Asks the charge of `scope` to run a turn now, for `by`, as if its timer had fired: the same
    /// as [`request_charge_wake`](Self::request_charge_wake) with no note, except that it adds
    /// nothing while a turn is running or a wake without a note already waits, so a person's
    /// repeated asks never run a turn twice. The check and the write are one change of the record.
    ///
    /// # Errors
    ///
    /// As `request_charge_wake`.
    fn wake_charge_now(&self, scope: &str, by: &str) -> Result<ChargeWake, ChargeError>;

    /// Asks the Station that holds the charge of `scope` to end its standing Run and take its next
    /// turn in a fresh one that is given the logbook, for `by`. It never kills a turn under way:
    /// asked during one, it is still `Requested` and is taken when the turn ends. A restart
    /// already waiting answers `Pending` and adds none.
    ///
    /// # Errors
    ///
    /// As `request_charge_wake`.
    fn restart_charge(&self, scope: &str, by: &str) -> Result<ChargeWake, ChargeError>;

    /// Records that `by` saw the charge of `scope` fail its last turns: the failed-turn count
    /// starts again and the logbook says who. It needs no lease: a person's word, not a holder's
    /// write.
    ///
    /// # Errors
    ///
    /// `NotFound` when the charge has never been claimed; `Io` for an empty or invalid `by` or a
    /// Registry failure.
    fn acknowledge_charge(&self, scope: &str, by: &str) -> Result<ChargeRecord, ChargeError>;

    /// The record of the charge of `scope`.
    ///
    /// # Errors
    ///
    /// For an invalid scope, or when the record cannot be read.
    fn charge(&self, scope: &str) -> io::Result<Option<ChargeRecord>>;

    /// Every charge record, by scope.
    ///
    /// # Errors
    ///
    /// When a record cannot be read.
    fn charges(&self) -> io::Result<Vec<ChargeRecord>>;
}

fn invalid_input(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// Checks a scope as the Registry keys it.
pub(super) fn validate_scope(scope: &str) -> io::Result<()> {
    scope
        .parse::<ChargeScope>()
        .map(drop)
        .map_err(invalid_input)
}

fn validate_agent(agent: &str) -> io::Result<()> {
    if agent.trim().is_empty() || agent.len() > 256 || agent.chars().any(char::is_control) {
        return Err(invalid_input(
            "a charge's Agent must be 1-256 bytes with no control characters",
        ));
    }
    Ok(())
}

/// `text` cut to `limit` bytes on a character boundary.
fn cut(mut text: String, limit: Limit) -> String {
    let room = limit.or_max();
    if text.len() > room {
        let mut end = room;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// Keeps the newest `limit` of `items`.
fn keep_newest<T>(items: &mut Vec<T>, limit: Limit) {
    let room = limit.or_max();
    if items.len() > room {
        items.drain(..items.len() - room);
    }
}

/// Settles the controls of a turn whose Station stopped before it ended: each waits again the first
/// time, so an ask is not lost with the Station, and is kept as taken the second, so a turn that
/// brings its Station down is not started for ever. The log entry says how many wait again.
fn settle_unfinished(
    record: &mut ChargeRecord,
    now: f64,
    limits: &ChargeLimits,
) -> Option<ChargeLogEntry> {
    let mut again = 0;
    let (lost, mut waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut record.controls)
        .into_iter()
        .partition(|control| control.is_taken() && control.lost_turn_at.is_some());
    for control in waiting.iter_mut().filter(|control| control.is_taken()) {
        control.lost_turn_at = control.turn_at.or(control.taken_at);
        control.wait_again();
        again += 1;
    }
    record.controls = waiting;
    let ended = lost.len();
    record.taken.extend(lost.into_iter().map(|mut control| {
        if control.message {
            control.note = ControlNote::default();
        }
        control
    }));
    keep_newest(&mut record.taken, limits.controls);
    (again + ended > 0).then(|| {
        ChargeLogEntry::new(
            "wake",
            format!(
                "a turn began and its Station stopped before it ended: {again} of the wakes it was \
                 for wait again, and {ended} that had already waited again do not"
            ),
            now,
        )
    })
}

fn append_log(record: &mut ChargeRecord, entries: Vec<ChargeLogEntry>, limits: &ChargeLimits) {
    for mut entry in entries {
        entry.text = cut(entry.text, limits.entry_bytes);
        record.logbook.push(entry);
    }
    keep_newest(&mut record.logbook, limits.logbook);
}

/// The charge of `scope` claimed by `station` at `now`: `existing` taken, renewed or taken over,
/// or a new record.
pub(super) fn claim(
    existing: Option<ChargeRecord>,
    (scope, agent, station): (&str, &str, &str),
    ttl: Duration,
    now: f64,
    limits: &ChargeLimits,
) -> Result<ChargeRecord, ChargeError> {
    validate_scope(scope)?;
    validate_agent(agent)?;
    validate_station_id(station)?;
    let lease_expires = now + ttl.as_secs_f64();
    let Some(mut record) = existing else {
        return Ok(ChargeRecord {
            scope: scope.to_owned(),
            agent: agent.to_owned(),
            station: station.to_owned(),
            fence: 1,
            lease_expires,
            opened_at: now,
            provider_id: None,
            handler: None,
            last_wake: None,
            next_wake: None,
            context_tokens: None,
            turns: Vec::new(),
            logbook: Vec::new(),
            seen: Vec::new(),
            controls: Vec::new(),
            taken: Vec::new(),
            failed_turns: 0,
            failing: None,
            running_since: None,
            approvals: Vec::new(),
            triage: ChargeTriage::default(),
            ran_on: None,
            notices_unchanged: None,
            spent: Vec::new(),
        });
    };
    let mut log = Vec::new();
    if record.station != station {
        if now < record.lease_expires {
            return Err(ChargeError::HeldBy(record.station));
        }
        log.push(ChargeLogEntry::new(
            "station",
            format!(
                "Station {station} took the charge over from Station {}, whose lease lapsed",
                record.station
            ),
            now,
        ));
        record.station = station.to_owned();
        record.fence = record.fence.saturating_add(1);
        record.running_since = None;
        log.extend(settle_unfinished(&mut record, now, limits));
    }
    if record.agent != agent {
        log.push(ChargeLogEntry::new(
            "agent",
            format!(
                "Agent {agent} keeps the charge in place of {}; its Run starts fresh",
                record.agent
            ),
            now,
        ));
        record.agent = agent.to_owned();
        record.provider_id = None;
        record.handler = None;
    }
    record.lease_expires = lease_expires;
    append_log(&mut record, log, limits);
    Ok(record)
}

/// `update` applied to `record` by `station` presenting `fence` at `now`.
pub(super) fn apply(
    record: &mut ChargeRecord,
    (station, fence): (&str, u64),
    renew: Option<Duration>,
    update: ChargeUpdate,
    now: f64,
    limits: &ChargeLimits,
) -> Result<(), ChargeError> {
    if record.station != station || record.fence != fence {
        return Err(ChargeError::Stale);
    }
    if let Some(run) = update.run {
        match run {
            Some((handler, run)) => {
                if run.is_empty() || run.len() > 512 || run.contains(char::is_control) {
                    return Err(invalid_input("a charge's provider ID is invalid").into());
                }
                record.handler = Some(handler);
                record.provider_id = Some(run);
            }
            None => {
                record.handler = None;
                record.provider_id = None;
            }
        }
    }
    if let Some(ran_on) = update.ran_on {
        record.ran_on = Some(ran_on);
    }
    if let Some(at) = update.last_wake {
        record.last_wake = Some(at);
    }
    if let Some(due) = update.next_wake {
        record.next_wake = due;
    }
    if let Some(at) = update.turn_at {
        record.turns.push(at);
    }
    if let Some(tokens) = update.context_tokens {
        record.context_tokens = Some(tokens);
    }
    if let Some((agent, handler, run)) = update.triage_run {
        if run.is_empty() || run.len() > 512 || run.contains(char::is_control) {
            return Err(invalid_input("a charge's triage provider ID is invalid").into());
        }
        record.triage.agent = Some(agent);
        record.triage.handler = Some(handler);
        record.triage.provider_id = Some(run);
    }
    if let Some(at) = update.triage_turn_at {
        record.triage.turns.push(at);
    }
    if let Some(tokens) = update.triage_context_tokens {
        record.triage.context_tokens = Some(tokens);
    }
    record
        .triage
        .turns
        .retain(|at| *at > now - TURN_WINDOW_SECS);
    record.turns.retain(|at| *at > now - TURN_WINDOW_SECS);
    if update.idle || update.turn_failed.is_some() {
        record.running_since = None;
    }
    if let Some(at) = update.running_since {
        record.running_since = Some(at);
    }
    if let Some(failed) = update.turn_failed {
        record.failed_turns = if failed {
            record.failed_turns.saturating_add(1)
        } else {
            0
        };
        record.failing = if failed { update.failure } else { None };
    }
    if let Some(found) = update.notices_unchanged {
        record.notices_unchanged = found;
    }
    if !update.spent.is_empty() {
        let day = utc_day(now as i64);
        match record.spent.iter_mut().find(|kept| kept.day == day) {
            Some(kept) => kept.spent.add(&update.spent),
            None => record.spent.push(ChargeDay::new(day, update.spent)),
        }
        keep_newest(&mut record.spent, limits.spent_days);
    }
    append_log(record, update.log, limits);
    if let Some(mut approvals) = update.approvals {
        keep_newest(&mut approvals, limits.seen);
        record.approvals = approvals;
    }
    if let Some(mut seen) = update.seen {
        keep_newest(&mut seen, limits.seen);
        record.seen = seen;
    }
    // A turn that began took its wakes in the same write that records it running.
    if let Some(at) = update.running_since {
        for control in record
            .controls
            .iter_mut()
            .filter(|control| update.started_controls.contains(&control.id))
        {
            control.taken_at.get_or_insert(at);
            control.taken_by.get_or_insert_with(|| station.to_owned());
            control.turn_at.get_or_insert(at);
        }
    }
    for control in record
        .controls
        .iter_mut()
        .filter(|control| update.untaken_controls.contains(&control.id))
    {
        control.wait_again();
    }
    // A turn that ended keeps the wakes it took: what came of them stays readable.
    let run = record.provider_id.clone();
    let (ended, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut record.controls)
        .into_iter()
        .partition(|control| update.taken_controls.contains(&control.id));
    record.controls = waiting;
    for mut control in ended {
        control.taken_at.get_or_insert(now);
        control.taken_by.get_or_insert_with(|| station.to_owned());
        control.run = run.clone();
        // The Run ledger holds what was said: a kept copy would only fill the record.
        if control.message {
            control.note = ControlNote::default();
        }
        record.taken.push(control);
    }
    keep_newest(&mut record.taken, limits.controls);
    if update.idle
        && let Some(entry) = settle_unfinished(record, now, limits)
    {
        append_log(record, vec![entry], limits);
    }
    if let Some(ttl) = renew {
        record.lease_expires = now + ttl.as_secs_f64();
    }
    Ok(())
}

/// `record` with its failed turns acknowledged by `by` at `now`.
pub(super) fn acknowledge(
    record: &mut ChargeRecord,
    by: &str,
    now: f64,
    limits: &ChargeLimits,
) -> Result<(), ChargeError> {
    if by.trim().is_empty() || by.len() > 256 || by.chars().any(char::is_control) {
        return Err(invalid_input("who acknowledged a charge must be 1-256 bytes").into());
    }
    let failed = std::mem::take(&mut record.failed_turns);
    record.failing = None;
    append_log(
        record,
        vec![ChargeLogEntry::new(
            "acknowledged",
            format!("{by} acknowledged its failed turns ({failed} in a row)"),
            now,
        )],
        limits,
    );
    Ok(())
}

/// A wake of `record` from `by` at `now`, unless a turn is under way or one already waits.
pub(super) fn wake_now(
    record: &mut ChargeRecord,
    by: &str,
    now: f64,
    limits: &ChargeLimits,
) -> Result<ChargeWake, ChargeError> {
    if let Some(since) = record.running_since
        && now < record.lease_expires
    {
        return Ok(ChargeWake::Running { since });
    }
    // Every other control carries its text in its note, so an empty one is a wake.
    if let Some(waiting) = record
        .controls
        .iter()
        .find(|control| control.note.is_empty() && !control.restart && !control.is_taken())
    {
        return Ok(ChargeWake::Pending(waiting.clone()));
    }
    add_control(record, by, ControlNote::default(), now, limits).map(ChargeWake::Requested)
}

/// A restart of `record` from `by` at `now`, unless one already waits. A turn under way is not
/// cut: the restart waits for it and is `Running` until it ends.
pub(super) fn restart_now(
    record: &mut ChargeRecord,
    by: &str,
    now: f64,
    limits: &ChargeLimits,
) -> Result<ChargeWake, ChargeError> {
    if let Some(waiting) = record
        .controls
        .iter()
        .find(|control| control.restart && !control.is_taken())
    {
        return Ok(ChargeWake::Pending(waiting.clone()));
    }
    let mut control = add_control(record, by, ControlNote::default(), now, limits)?;
    control.restart = true;
    if let Some(stored) = record.controls.last_mut() {
        stored.restart = true;
    }
    // Asked during a turn, it is taken when the turn ends.
    Ok(ChargeWake::Requested(control))
}

/// A control from `by` with `note`, added to `record` at `now`.
pub(super) fn add_control(
    record: &mut ChargeRecord,
    by: &str,
    note: ControlNote,
    now: f64,
    limits: &ChargeLimits,
) -> Result<ChargeControl, ChargeError> {
    keep_control(record, (by, note, false), limits.entry_bytes, now, limits)
}

/// Adds the message `text` of `by`, one of its own turns.
pub(super) fn add_message(
    record: &mut ChargeRecord,
    by: &str,
    text: &str,
    now: f64,
    limits: &ChargeLimits,
) -> Result<ChargeControl, ChargeError> {
    if text.trim().is_empty() {
        return Err(invalid_input("a message to a charge is not blank").into());
    }
    let text = ControlNote::Text(text.replace("\r\n", "\n"));
    keep_control(record, (by, text, true), limits.message_bytes, now, limits)
}

fn keep_control(
    record: &mut ChargeRecord,
    (by, note, message): (&str, ControlNote, bool),
    bytes: Limit,
    now: f64,
    limits: &ChargeLimits,
) -> Result<ChargeControl, ChargeError> {
    if by.trim().is_empty() || by.len() > 256 || by.chars().any(char::is_control) {
        return Err(invalid_input("who asked a charge to wake must be 1-256 bytes").into());
    }
    // A resource note is bounded as it is stored; its JSON escapes control characters.
    let (length, controls) = match &note {
        ControlNote::Text(text) => (
            text.len(),
            text.chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t')),
        ),
        ControlNote::Resource(resource) => (
            serde_json::to_string(resource)
                .map_err(io::Error::other)?
                .len(),
            false,
        ),
    };
    if !bytes.allows(length) || controls {
        return Err(invalid_input("a control's note is over its bound or holds controls").into());
    }
    if !limits.controls.allows(record.controls.len() + 1) {
        return Err(invalid_input("too many controls wait for this charge").into());
    }
    let control = ChargeControl {
        id: uuid::Uuid::now_v7().to_string(),
        by: by.to_owned(),
        note,
        at: now,
        restart: false,
        message,
        taken_at: None,
        taken_by: None,
        turn_at: None,
        run: None,
        lost_turn_at: None,
    };
    record.controls.push(control.clone());
    Ok(control)
}

/// The stored form of `record`, refused past its bound.
pub(super) fn record_json(record: &ChargeRecord, limits: &ChargeLimits) -> io::Result<String> {
    validate_scope(&record.scope)?;
    let text = serde_json::to_string(record).map_err(io::Error::other)?;
    if !limits.record_bytes.allows(text.len()) {
        return Err(invalid_data("charge record exceeds the size limit"));
    }
    Ok(text)
}

/// Reads a stored record.
pub(super) fn parse_record(text: &[u8], limits: &ChargeLimits) -> io::Result<ChargeRecord> {
    if !limits.record_bytes.allows(text.len()) {
        return Err(invalid_data("charge record exceeds the size limit"));
    }
    serde_json::from_slice(text)
        .map_err(|error| invalid_data(format!("invalid charge record: {error}")))
}

impl FileRegistry {
    fn charges_dir(&self) -> PathBuf {
        self.root.join("charges")
    }

    fn charge_path(&self, scope: &str) -> PathBuf {
        self.charges_dir()
            .join(format!("{}.json", hex_digest(scope.as_bytes())))
    }

    fn read_charge(&self, scope: &str) -> io::Result<Option<ChargeRecord>> {
        match fs::read(self.charge_path(scope)) {
            Ok(bytes) => parse_record(&bytes, &self.current_limits().charges).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn write_charge(&self, record: &ChargeRecord) -> io::Result<()> {
        let text = record_json(record, &self.current_limits().charges)?;
        self.write_atomic(&self.charge_path(&record.scope), text.as_bytes())
    }

    /// Changes the record of `scope` under the directory lock.
    fn change_charge<T>(
        &self,
        scope: &str,
        change: impl FnOnce(&mut ChargeRecord, f64) -> Result<T, ChargeError>,
    ) -> Result<(T, ChargeRecord), ChargeError> {
        validate_scope(scope)?;
        let _lock = self.lock()?;
        let mut record = self.read_charge(scope)?.ok_or(ChargeError::NotFound)?;
        let done = change(&mut record, unix_time()?)?;
        self.write_charge(&record)?;
        Ok((done, record))
    }
}

impl ChargeStore for FileRegistry {
    fn claim_charge(
        &self,
        scope: &str,
        agent: &str,
        station: &str,
        ttl: Duration,
    ) -> Result<ChargeRecord, ChargeError> {
        validate_scope(scope)?;
        let limits = &self.current_limits().charges;
        let _lock = self.lock()?;
        let existing = self.read_charge(scope)?;
        if existing.is_none()
            && fs::read_dir(self.charges_dir())
                .is_ok_and(|entries| !limits.records.allows(entries.count() + 1))
        {
            return Err(io::Error::other("too many charge records").into());
        }
        let record = claim(existing, (scope, agent, station), ttl, unix_time()?, limits)?;
        self.write_charge(&record)?;
        Ok(record)
    }

    fn update_charge(
        &self,
        scope: &str,
        station: &str,
        fence: u64,
        renew: Option<Duration>,
        update: ChargeUpdate,
    ) -> Result<ChargeRecord, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| {
            apply(record, (station, fence), renew, update, now, &limits)
        })
        .map(|((), record)| record)
    }

    fn request_charge_wake(
        &self,
        scope: &str,
        by: &str,
        note: &str,
    ) -> Result<ChargeControl, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| {
            add_control(record, by, note.into(), now, &limits)
        })
        .map(|(control, _)| control)
    }

    fn leave_resource_note(
        &self,
        scope: &str,
        by: &str,
        note: ResourceNote,
    ) -> Result<ChargeControl, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| {
            add_control(record, by, ControlNote::Resource(note), now, &limits)
        })
        .map(|(control, _)| control)
    }

    fn send_charge_message(
        &self,
        scope: &str,
        by: &str,
        text: &str,
    ) -> Result<ChargeControl, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| {
            add_message(record, by, text, now, &limits)
        })
        .map(|(control, _)| control)
    }

    fn wake_charge_now(&self, scope: &str, by: &str) -> Result<ChargeWake, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| wake_now(record, by, now, &limits))
            .map(|(wake, _)| wake)
    }

    fn restart_charge(&self, scope: &str, by: &str) -> Result<ChargeWake, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| restart_now(record, by, now, &limits))
            .map(|(wake, _)| wake)
    }

    fn acknowledge_charge(&self, scope: &str, by: &str) -> Result<ChargeRecord, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| acknowledge(record, by, now, &limits))
            .map(|((), record)| record)
    }

    fn charge(&self, scope: &str) -> io::Result<Option<ChargeRecord>> {
        validate_scope(scope)?;
        self.read_charge(scope)
    }

    fn charges(&self) -> io::Result<Vec<ChargeRecord>> {
        let entries = match fs::read_dir(self.charges_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut records = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            records.push(parse_record(
                &fs::read(&path)?,
                &self.current_limits().charges,
            )?);
        }
        records.sort_by(|left, right| left.scope.cmp(&right.scope));
        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};

    backend_tests!(
        a_charge_is_claimed_renewed_and_taken_over_only_once_its_lease_lapses,
        only_the_holder_writes_and_the_logbook_keeps_the_newest,
        a_control_waits_until_the_holder_takes_it,
        a_message_is_kept_whole_until_its_turn_and_its_words_go_with_it,
        a_wake_names_the_turn_it_started,
        a_wake_whose_station_stopped_mid_turn_is_taken_again_once_and_never_twice,
        a_turn_that_ran_no_harness_gives_its_wakes_back,
        failed_turns_are_counted_and_an_acknowledgement_or_a_good_turn_clears_them,
        a_restart_keeps_a_charge_degraded,
        a_wake_now_waits_once_and_is_refused_while_a_turn_runs,
        a_restart_waits_once_is_taken_with_its_flag_and_a_next_wake_is_kept,
        the_triage_agents_run_turns_and_logbook_lines_are_kept_apart_from_the_charges,
        a_turns_revision_and_route_are_kept_on_the_charge,
        what_the_turns_took_is_added_to_the_day,
    );

    const LONG: Duration = Duration::from_secs(600);

    fn took(input: u64, output: u64) -> ChargeUpdate {
        let mut update = ChargeUpdate::default();
        update.spent.input = input;
        update.spent.output = output;
        update
    }

    fn what_the_turns_took_is_added_to_the_day(store: &dyn Store) {
        let registry = store.handle();
        let claimed = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        assert!(claimed.spent.is_empty(), "no turn has run yet");
        for update in [took(700, 20), ChargeUpdate::default(), took(300, 5)] {
            registry
                .update_charge("operation:G", "station-a", 1, None, update)
                .unwrap();
        }
        let kept = registry.charge("operation:G").unwrap().unwrap().spent;
        // A midnight between the writes puts them on two days.
        let input: u64 = kept.iter().map(|day| day.spent.input).sum();
        let output: u64 = kept.iter().map(|day| day.spent.output).sum();
        assert_eq!((input, output), (1_000, 25), "{kept:?}");
        assert!(kept.len() <= 2, "{kept:?}");
    }

    #[test]
    fn a_charge_keeps_the_last_days_of_what_it_took() {
        const DAY: f64 = 86_400.0;
        let mut limits = ChargeLimits::default();
        limits.spent_days = Limit::at(2);
        let mut record: ChargeRecord = serde_json::from_value(serde_json::json!({
            "scope": "operation:G", "agent": "00", "station": "s", "fence": 1,
            "lease_expires": 1e9, "opened_at": 1.0
        }))
        .unwrap();
        for (at, input) in [(0.0, 1), (DAY, 2), (DAY + 5.0, 4), (2.0 * DAY, 8)] {
            apply(&mut record, ("s", 1), None, took(input, 0), at, &limits).unwrap();
        }
        let days: Vec<(&str, u64)> = record
            .spent
            .iter()
            .map(|day| (day.day.as_str(), day.spent.input))
            .collect();
        assert_eq!(days, [("1970-01-02", 6), ("1970-01-03", 8)]);
    }

    fn a_turns_revision_and_route_are_kept_on_the_charge(store: &dyn Store) {
        let registry = store.handle();
        let claimed = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        assert_eq!(claimed.ran_on, None, "nothing has run yet");
        let ran_on = RanOn::new(
            Some("12".to_owned()),
            crate::directorates::m::roster::RouteRef::new(
                "claude",
                Some("opus".to_owned()),
                Some("team".to_owned()),
            ),
        );
        let written = registry
            .update_charge(
                "operation:G",
                "station-a",
                1,
                None,
                ChargeUpdate::default().ran_on(ran_on.clone()),
            )
            .unwrap();
        assert_eq!(written.ran_on.as_ref(), Some(&ran_on));
        let untouched = registry
            .update_charge("operation:G", "station-a", 1, None, ChargeUpdate::default())
            .unwrap();
        assert_eq!(
            untouched.ran_on.as_ref(),
            Some(&ran_on),
            "a later write keeps it"
        );
        assert_eq!(
            registry.charge("operation:G").unwrap().unwrap().ran_on,
            Some(ran_on),
            "read back as written"
        );
    }

    fn the_triage_agents_run_turns_and_logbook_lines_are_kept_apart_from_the_charges(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        let now = unix_time().unwrap();
        let written = registry
            .update_charge(
                "operation:G",
                "station-a",
                1,
                None,
                ChargeUpdate::default()
                    .woke(now, false)
                    .triage_turn(now)
                    .triage_run("cheap", "mock", "triage-run-1")
                    .log(ChargeLogEntry::new("triage", "settled it", now).by("cheap")),
            )
            .unwrap();
        assert_eq!(written.triage.agent.as_deref(), Some("cheap"));
        assert_eq!(written.triage.provider_id.as_deref(), Some("triage-run-1"));
        assert_eq!(written.triage.turns, [now]);
        assert!(
            written.turns.is_empty(),
            "the charge's own hour is untouched"
        );
        assert!(written.provider_id.is_none(), "so is its own Run");
        let kept = registry.charge("operation:G").unwrap().unwrap();
        assert_eq!(kept, written, "read back as written");
        assert_eq!(kept.logbook[0].agent.as_deref(), Some("cheap"));
        assert_eq!(kept.triage_turns_since(now - 1.0), 1);
    }

    fn a_charge_is_claimed_renewed_and_taken_over_only_once_its_lease_lapses(store: &dyn Store) {
        let registry = store.handle();
        assert!(registry.charge("operation:G").unwrap().is_none());
        let first = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        assert_eq!((first.station.as_str(), first.fence), ("station-a", 1));
        let renewed = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        assert_eq!(renewed.fence, 1, "the holder renews under its own token");
        assert!(matches!(
            registry.claim_charge("operation:G", "00", "station-b", LONG),
            Err(ChargeError::HeldBy(station)) if station == "station-a"
        ));
        registry
            .update_charge(
                "operation:G",
                "station-a",
                1,
                Some(Duration::ZERO),
                ChargeUpdate::default().run("mock", "provider-1"),
            )
            .unwrap();
        let taken = wait_for_takeover(registry.as_ref(), "operation:G", "station-b");
        assert_eq!(taken.fence, 2);
        assert_eq!(taken.provider_id.as_deref(), Some("provider-1"));
        assert_eq!(taken.logbook.last().unwrap().kind, "station");
        assert!(matches!(
            registry.update_charge("operation:G", "station-a", 1, None, ChargeUpdate::default()),
            Err(ChargeError::Stale)
        ));
        let other_agent = registry
            .claim_charge("operation:G", "M", "station-b", LONG)
            .unwrap();
        assert_eq!(other_agent.provider_id, None, "another Agent's Run");
        assert!(registry.claim_charge("theater:x", "00", "a", LONG).is_err());
        assert_eq!(
            registry
                .charges()
                .unwrap()
                .iter()
                .map(|record| record.scope.as_str())
                .collect::<Vec<_>>(),
            ["operation:G"]
        );
    }

    fn wait_for_takeover<R: ChargeStore + ?Sized>(
        registry: &R,
        scope: &str,
        station: &str,
    ) -> ChargeRecord {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            match registry.claim_charge(scope, "00", station, LONG) {
                Ok(record) => return record,
                Err(ChargeError::HeldBy(_)) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn only_the_holder_writes_and_the_logbook_keeps_the_newest(store: &dyn Store) {
        let registry = store.handle();
        let record = registry.claim_charge("m", "M", "hq", LONG).unwrap();
        let limits = ChargeLimits::default();
        let mut update = ChargeUpdate::default().woke(100.0, true);
        for at in 0..limits.logbook.or_max() + 5 {
            update = update.log(ChargeLogEntry::new("turn", format!("turn {at}"), 1.0));
        }
        update = update.log(ChargeLogEntry::new(
            "turn",
            "x".repeat(10 * KIB as usize),
            1.0,
        ));
        let written = registry
            .update_charge("m", "hq", record.fence, None, update)
            .unwrap();
        assert_eq!(written.logbook.len(), limits.logbook.or_max());
        assert_eq!(written.logbook[0].text, "turn 6", "the oldest go");
        assert_eq!(
            written.logbook.last().unwrap().text.len(),
            limits.entry_bytes.or_max(),
            "a long entry is cut"
        );
        assert_eq!(written.last_wake, Some(100.0));
        assert!(
            written.turns.is_empty(),
            "a turn older than the hour is not kept"
        );
        assert!(matches!(
            registry.update_charge(
                "m",
                "elsewhere",
                record.fence,
                None,
                ChargeUpdate::default()
            ),
            Err(ChargeError::Stale)
        ));
        assert!(matches!(
            registry.update_charge("m", "hq", record.fence + 1, None, ChargeUpdate::default()),
            Err(ChargeError::Stale)
        ));
        assert!(matches!(
            registry.update_charge("station:x", "hq", 1, None, ChargeUpdate::default()),
            Err(ChargeError::NotFound)
        ));
    }

    fn a_control_waits_until_the_holder_takes_it(store: &dyn Store) {
        let registry = store.handle();
        assert!(matches!(
            registry.request_charge_wake("station:s", "person-1", ""),
            Err(ChargeError::NotFound)
        ));
        let record = registry
            .claim_charge("station:s", "chief", "s", LONG)
            .unwrap();
        let control = registry
            .request_charge_wake("station:s", "person-1", "look at the disk")
            .unwrap();
        assert!(registry.request_charge_wake("station:s", " ", "").is_err());
        let waiting = registry.charge("station:s").unwrap().unwrap();
        assert_eq!(waiting.controls.len(), 1);
        let kept = &waiting.controls[0];
        assert_eq!(
            (&kept.id, &kept.by, &kept.note),
            (&control.id, &control.by, &control.note)
        );
        // A time read back from JSON may differ in its last place.
        assert!((kept.at - control.at).abs() < 1e-6);
        let taken = registry
            .update_charge(
                "station:s",
                "s",
                record.fence,
                None,
                ChargeUpdate::default().took_controls(vec![control.id]),
            )
            .unwrap();
        assert!(taken.controls.is_empty());
    }

    fn a_message_is_kept_whole_until_its_turn_and_its_words_go_with_it(store: &dyn Store) {
        let mut limits = crate::RegistryLimits::default();
        limits.charges.entry_bytes = Limit::at(8);
        limits.charges.message_bytes = Limit::at(40);
        let registry = store.handle_with(limits);
        assert!(matches!(
            registry.send_charge_message("operation:G", "ana", "hello"),
            Err(ChargeError::NotFound)
        ));
        let record = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        // Longer than a logbook line may be, and within its own limit.
        let sent = registry
            .send_charge_message("operation:G", "ana", "what is\r\nG-1 doing now?")
            .unwrap();
        assert!(sent.message && !sent.restart);
        for refused in ["", "  \n", &"x".repeat(41)] {
            assert!(
                registry
                    .send_charge_message("operation:G", "ana", refused)
                    .is_err(),
                "{refused:?}"
            );
        }
        let waiting = registry.charge("operation:G").unwrap().unwrap();
        assert_eq!(waiting.controls.len(), 1);
        assert_eq!(
            waiting.controls[0].note.text(),
            Some("what is\nG-1 doing now?")
        );
        let taken = registry
            .update_charge(
                "operation:G",
                "station-a",
                record.fence,
                None,
                ChargeUpdate::default().took_controls(vec![sent.id.clone()]),
            )
            .unwrap();
        assert!(taken.controls.is_empty());
        let kept = taken.taken.iter().find(|one| one.id == sent.id).unwrap();
        assert_eq!((kept.by.as_str(), kept.note.text()), ("ana", Some("")));
    }

    fn a_wake_names_the_turn_it_started(store: &dyn Store) {
        let registry = store.handle();
        let record = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        let ChargeWake::Requested(wake) =
            registry.wake_charge_now("operation:G", "person-1").unwrap()
        else {
            panic!("an idle charge takes the wake");
        };
        // Taken with the write that records the turn running: one write, not two.
        let started = registry
            .update_charge(
                "operation:G",
                "station-a",
                record.fence,
                None,
                ChargeUpdate::default().started(2_000.0, vec![wake.id.clone()]),
            )
            .unwrap();
        let taken = &started.controls[0];
        assert_eq!(
            (taken.taken_at, taken.turn_at, taken.taken_by.as_deref()),
            (Some(2_000.0), Some(2_000.0), Some("station-a"))
        );
        assert_eq!(started.running_since, Some(2_000.0));
        let kept = registry.charge("operation:G").unwrap().unwrap();
        assert_eq!(kept.controls, started.controls, "a stored wake survives");
        // The turn ends with no Run of its own: the wake still names the turn.
        let over = registry
            .update_charge(
                "operation:G",
                "station-a",
                record.fence,
                None,
                ChargeUpdate::default()
                    .took_controls(vec![wake.id.clone()])
                    .turn_ended(false),
            )
            .unwrap();
        assert!(over.controls.is_empty(), "a taken wake is never told again");
        assert_eq!(over.taken.len(), 1);
        assert_eq!(over.taken[0].id, wake.id);
        assert_eq!(over.taken[0].turn_at, Some(2_000.0));
        let ChargeWake::Requested(next) =
            registry.wake_charge_now("operation:G", "person-2").unwrap()
        else {
            panic!("a taken wake does not answer a new ask");
        };
        assert_ne!(next.id, wake.id);
        // A turn that ended names the Run it took.
        let ended = registry
            .update_charge(
                "operation:G",
                "station-a",
                record.fence,
                None,
                ChargeUpdate::default()
                    .run("claude", "run-1")
                    .took_controls(vec![next.id.clone()]),
            )
            .unwrap();
        assert_eq!(ended.taken.len(), 2);
        assert_eq!(ended.taken[1].run.as_deref(), Some("run-1"));
    }

    fn a_wake_whose_station_stopped_mid_turn_is_taken_again_once_and_never_twice(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        let first = registry
            .claim_charge("operation:G", "00", "station-a", Duration::from_millis(40))
            .unwrap();
        let ChargeWake::Requested(wake) =
            registry.wake_charge_now("operation:G", "person-1").unwrap()
        else {
            panic!("an idle charge takes the wake");
        };
        let start = |station: &str, fence: u64, at: f64| {
            registry
                .update_charge(
                    "operation:G",
                    station,
                    fence,
                    None,
                    ChargeUpdate::default().started(at, vec![wake.id.clone()]),
                )
                .unwrap()
        };
        start("station-a", first.fence, 2_000.0);
        // Its Station is gone and another takes the charge over: the ask is not lost with it.
        std::thread::sleep(Duration::from_millis(60));
        let second = registry
            .claim_charge("operation:G", "00", "station-b", LONG)
            .unwrap();
        assert_eq!(second.controls.len(), 1);
        assert_eq!(second.controls[0].id, wake.id);
        assert!(!second.controls[0].is_taken(), "it waits again");
        assert_eq!(second.controls[0].lost_turn_at, Some(2_000.0));
        assert!(second.taken.is_empty());
        assert_eq!(second.logbook.last().unwrap().kind, "wake");

        // The second Station stops too, and starts again under its own lease: it is not taken a
        // third time, and the record says which turn it last started.
        start("station-b", second.fence, 3_000.0);
        let over = registry
            .update_charge(
                "operation:G",
                "station-b",
                second.fence,
                None,
                ChargeUpdate::default().idle(),
            )
            .unwrap();
        assert!(over.controls.is_empty(), "never twice");
        assert_eq!(over.taken.len(), 1);
        assert_eq!(
            (over.taken[0].lost_turn_at, over.taken[0].turn_at),
            (Some(2_000.0), Some(3_000.0))
        );
        assert!(matches!(
            registry.wake_charge_now("operation:G", "person-1").unwrap(),
            ChargeWake::Requested(next) if next.id != wake.id
        ));
    }

    fn a_turn_that_ran_no_harness_gives_its_wakes_back(store: &dyn Store) {
        let registry = store.handle();
        let record = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        let ChargeWake::Requested(wake) =
            registry.wake_charge_now("operation:G", "person-1").unwrap()
        else {
            panic!("an idle charge takes the wake");
        };
        let write = |update: ChargeUpdate| {
            registry
                .update_charge("operation:G", "station-a", record.fence, None, update)
                .unwrap()
        };
        assert!(
            write(ChargeUpdate::default().started(5.0, vec![wake.id.clone()])).controls[0]
                .is_taken()
        );
        let back = write(
            ChargeUpdate::default()
                .not_taken(vec![wake.id.clone()])
                .turn_ended(true),
        );
        assert!(!back.controls[0].is_taken(), "it waits again");
        assert!(back.taken.is_empty());
    }

    fn a_wake_now_waits_once_and_is_refused_while_a_turn_runs(store: &dyn Store) {
        let registry = store.handle();
        assert!(matches!(
            registry.wake_charge_now("operation:G", "person-1"),
            Err(ChargeError::NotFound)
        ));
        let record = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        let ChargeWake::Requested(first) =
            registry.wake_charge_now("operation:G", "person-1").unwrap()
        else {
            panic!("an idle charge takes the wake");
        };
        assert_eq!(
            (first.by.as_str(), first.note.text()),
            ("person-1", Some(""))
        );
        // A second ask before the Station takes the first adds nothing: one turn answers both.
        assert_eq!(
            registry.wake_charge_now("operation:G", "person-2").unwrap(),
            ChargeWake::Pending(first.clone())
        );
        assert_eq!(
            registry
                .charge("operation:G")
                .unwrap()
                .unwrap()
                .controls
                .len(),
            1
        );

        // The Station takes it and begins the turn.
        registry
            .update_charge(
                "operation:G",
                "station-a",
                record.fence,
                None,
                ChargeUpdate::default()
                    .took_controls(vec![first.id])
                    .running(50.0),
            )
            .unwrap();
        assert_eq!(
            registry.wake_charge_now("operation:G", "person-1").unwrap(),
            ChargeWake::Running { since: 50.0 }
        );
        assert!(
            registry
                .charge("operation:G")
                .unwrap()
                .unwrap()
                .controls
                .is_empty(),
            "a turn under way is not given a second one"
        );

        // The turn ends: the next ask is taken again.
        registry
            .update_charge(
                "operation:G",
                "station-a",
                record.fence,
                None,
                ChargeUpdate::default().turn_ended(false),
            )
            .unwrap();
        assert!(matches!(
            registry.wake_charge_now("operation:G", "person-1").unwrap(),
            ChargeWake::Requested(_)
        ));

        // A turn recorded by a Station whose lease lapsed is not running: nothing holds it.
        let gone = registry
            .claim_charge("station:s", "00", "station-a", Duration::ZERO)
            .unwrap();
        registry
            .update_charge(
                "station:s",
                "station-a",
                gone.fence,
                None,
                ChargeUpdate::default().running(1.0),
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(30));
        assert!(matches!(
            registry.wake_charge_now("station:s", "person-1").unwrap(),
            ChargeWake::Requested(_)
        ));
    }

    fn a_restart_waits_once_is_taken_with_its_flag_and_a_next_wake_is_kept(store: &dyn Store) {
        let registry = store.handle();
        assert!(matches!(
            registry.restart_charge("operation:G", "person-1"),
            Err(ChargeError::NotFound)
        ));
        let record = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        let ChargeWake::Requested(first) =
            registry.restart_charge("operation:G", "person-1").unwrap()
        else {
            panic!("an idle charge takes the restart");
        };
        assert!(first.restart);
        // A second ask before the Station takes the first adds nothing.
        assert_eq!(
            registry.restart_charge("operation:G", "person-2").unwrap(),
            ChargeWake::Pending(first.clone())
        );
        let kept = registry.charge("operation:G").unwrap().unwrap();
        assert_eq!(kept.controls.len(), 1);
        assert!(kept.controls[0].restart, "the flag survives the store");

        registry
            .update_charge(
                "operation:G",
                "station-a",
                record.fence,
                None,
                ChargeUpdate::default()
                    .took_controls(vec![first.id])
                    .next_wake(Some(1234.5)),
            )
            .unwrap();
        let after = registry.charge("operation:G").unwrap().unwrap();
        assert!(after.controls.is_empty());
        assert_eq!(after.next_wake, Some(1234.5));
    }

    /// A Station that takes the charge over (after a restart or a failover) reads the run of failed
    /// turns, how the last ended and the wait it left from the record; only a turn that ended well
    /// or a person's acknowledgement clears it, and neither a claim nor a renewal does.
    fn a_restart_keeps_a_charge_degraded(store: &dyn Store) {
        let registry = store.handle();
        let first = registry
            .claim_charge("operation:G", "00", "station-a", LONG)
            .unwrap();
        let failing = ChargeFailing::new("the model refused")
            .retry_after(4_102_444_800.0)
            .tools_unanswered(true);
        for _ in 0..3 {
            registry
                .update_charge(
                    "operation:G",
                    "station-a",
                    first.fence,
                    None,
                    ChargeUpdate::default()
                        .turn_ended(true)
                        .turn_failure(failing.clone())
                        .notices_unchanged(Some(NoticesUnchanged::new("d1", 2))),
                )
                .unwrap();
        }
        // Station A stops with its lease running out; B claims the charge.
        registry
            .update_charge(
                "operation:G",
                "station-a",
                first.fence,
                Some(Duration::ZERO),
                ChargeUpdate::default(),
            )
            .unwrap();
        let taken = wait_for_takeover(registry.as_ref(), "operation:G", "station-b");
        assert_eq!(taken.failed_turns, 3, "the count is the record's");
        assert_eq!(taken.failing.as_ref(), Some(&failing));
        // The wait its unchanged notices stood at goes over with it.
        let stood = NoticesUnchanged::new("d1", 2);
        assert_eq!(taken.notices_unchanged.as_ref(), Some(&stood));
        let renewed = registry
            .claim_charge("operation:G", "00", "station-b", LONG)
            .unwrap();
        assert_eq!(renewed.failed_turns, 3, "a renewal clears nothing");
        assert_eq!(renewed.failing.as_ref(), Some(&failing));
        // A turn that ended well clears it, and so does a person's acknowledgement.
        let cleared = registry
            .update_charge(
                "operation:G",
                "station-b",
                taken.fence,
                None,
                ChargeUpdate::default()
                    .turn_ended(false)
                    .notices_unchanged(None),
            )
            .unwrap();
        assert_eq!((cleared.failed_turns, cleared.failing), (0, None));
        assert_eq!(cleared.notices_unchanged, None);
        registry
            .update_charge(
                "operation:G",
                "station-b",
                taken.fence,
                None,
                ChargeUpdate::default()
                    .turn_ended(true)
                    .turn_failure(failing.clone()),
            )
            .unwrap();
        let acknowledged = registry
            .acknowledge_charge("operation:G", "person-1")
            .unwrap();
        assert_eq!((acknowledged.failed_turns, acknowledged.failing), (0, None));
    }

    fn failed_turns_are_counted_and_an_acknowledgement_or_a_good_turn_clears_them(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        assert!(matches!(
            registry.acknowledge_charge("station:a", "person-1"),
            Err(ChargeError::NotFound)
        ));
        let record = registry
            .claim_charge("station:a", "chief", "a", LONG)
            .unwrap();
        let fail = |failed: bool| {
            registry
                .update_charge(
                    "station:a",
                    "a",
                    record.fence,
                    None,
                    ChargeUpdate::default().turn_ended(failed),
                )
                .unwrap()
        };
        assert_eq!(fail(true).failed_turns, 1);
        assert_eq!(fail(true).failed_turns, 2);
        assert_eq!(fail(false).failed_turns, 0, "a turn that ended well");
        assert_eq!(fail(true).failed_turns, 1);
        assert!(registry.acknowledge_charge("station:a", " ").is_err());
        let acknowledged = registry
            .acknowledge_charge("station:a", "person-1")
            .unwrap();
        assert_eq!(acknowledged.failed_turns, 0);
        let last = acknowledged.logbook.last().unwrap();
        assert_eq!(last.kind, "acknowledged");
        assert!(last.text.contains("person-1"), "{last:?}");
        assert_eq!(registry.charge("station:a").unwrap().unwrap(), acknowledged);
    }
}
