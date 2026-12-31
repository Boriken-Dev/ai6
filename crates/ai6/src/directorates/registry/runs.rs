//! Run records: the shared, fenced record of every Agent Run.
//!
//! A Station's own Mission book dies with the Station; this record lives in the Registry so
//! another Station can see what was running and where. Whoever acts on a Run must hold
//! its lease, and every write presents the fencing token the lease was granted with. A token
//! is taken from the Headquarters election term and always grows past the previous holder's,
//! so a Station that lost its lease while paused cannot write after a new holder took over.

use std::fmt;
use std::fs;
use std::io;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::directorates::m::deliverables::Deliverable;
use crate::directorates::m::mission::MissionState;
use crate::directorates::m::placement::ExecutionMode;
use crate::directorates::m::roster::RouteRef;
use crate::directorates::medical::exposure::{Exposure, Restriction};
use crate::directorates::q::safehouse::{SafeHouseCheckpoint, StaleBase};

use super::accounts::AccountRef;

use super::backend::RegistryBackend;
use super::brief_data::OriginSweep;
use super::limits::RunLimits;
use super::mission_ids::{new_uid, run_handle};
use super::newer::{self, Kind};
use super::products::CUT_MARKER;
use super::store::{
    AuditRecord, BriefStore, FileRegistry, invalid_data, read_headquarters, unix_time,
};
use crate::bounds::Limit;

/// Where a Run stands, as far as the Registry knows.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "snake_case")]
pub enum RunStatus {
    /// The holder is running the Run.
    Active,
    /// A provider limit paused the Run until `parked_until`.
    Parked,
    /// The Run finished; it can no longer be taken or written.
    Ended,
    /// Its Station went dark and nothing could re-attach to the harness; a later run
    /// replaces it. Closed like `Ended`.
    Lost,
}

impl RunStatus {
    /// Whether the Run can no longer be taken or written.
    pub fn is_closed(self) -> bool {
        matches!(self, Self::Ended | Self::Lost)
    }
}

/// How a Run's harness was launched: what another Station needs to re-attach to it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub struct RunLaunch {
    /// The AgentHandler provider.
    pub handler: String,
    /// The terminal provider the harness runs in.
    pub terminal: String,
    /// The working directory, on the Theater.
    pub working_directory: String,
    /// The model, when the Agent names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The effort, when the Agent names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The pool its route names, when it names one; with the handler and model it says which
    /// route ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    /// Whether the harness runs on the Theater or acts on it from the Station.
    #[serde(default)]
    #[map(default)]
    pub mode: ExecutionMode,
    /// The key of the Run on the Theater's runner, when a runner supervises the harness;
    /// only such a Run can be re-attached by another Station.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// The clearance the harness was launched at, which fixed its tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance: Option<String>,
    /// The Agent codename the harness ran as. A scorecard groups Runs by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The overlays it was launched with, each at its digest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default)]
    pub overlays: Vec<crate::directorates::q::overlays::IssuedDigest>,
}

impl RunLaunch {
    /// A launch of `handler` in `terminal`, working in `working_directory`.
    pub fn new(
        handler: impl Into<String>,
        terminal: impl Into<String>,
        working_directory: impl Into<String>,
    ) -> Self {
        Self {
            handler: handler.into(),
            terminal: terminal.into(),
            working_directory: working_directory.into(),
            model: None,
            effort: None,
            pool: None,
            mode: ExecutionMode::default(),
            runner: None,
            clearance: None,
            agent: None,
            overlays: Vec::new(),
        }
    }

    /// Records the Agent codename the harness ran as.
    pub fn agent(mut self, agent: Option<String>) -> Self {
        self.agent = agent;
        self
    }

    /// Records the model and effort.
    pub fn model(mut self, model: Option<String>, effort: Option<String>) -> Self {
        self.model = model;
        self.effort = effort;
        self
    }

    /// Records the pool its route names.
    pub fn pool(mut self, pool: Option<String>) -> Self {
        self.pool = pool;
        self
    }

    /// Records the execution mode.
    pub fn mode(mut self, mode: ExecutionMode) -> Self {
        self.mode = mode;
        self
    }

    /// Records the overlays the harness was launched with.
    pub fn overlays(
        mut self,
        overlays: Vec<crate::directorates::q::overlays::IssuedDigest>,
    ) -> Self {
        self.overlays = overlays;
        self
    }

    /// Records the clearance the harness was launched at.
    pub fn clearance(mut self, clearance: Option<String>) -> Self {
        self.clearance = clearance;
        self
    }

    /// Records the runner's key for the Run.
    pub fn runner(mut self, key: impl Into<String>) -> Self {
        self.runner = Some(key.into());
        self
    }
}

/// Where the conversation a start gave the harness came from.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunHistory {
    /// A conversation with nothing before it.
    Fresh,
    /// The provider's own history, taken up by the ID it issued.
    Resumed {
        /// The provider's ID for the history.
        provider_id: String,
    },
    /// A new conversation that continues the work of an earlier Run, briefed on it instead
    /// of resumed.
    HandOff {
        /// The AI6 ID of that Run.
        run: String,
    },
}

impl guatiao::Schema for RunHistory {
    fn kind(alloc: guatiao::Alloc) -> guatiao::schema::KindBuilder {
        use guatiao::schema::{FieldBuilder, KindBuilder};

        // Serde stores a unit variant as a string and a data variant under its name.
        let variant = |tag, field| {
            let payload = KindBuilder::map_in(
                alloc,
                vec![FieldBuilder::new_in(alloc, field, KindBuilder::string_in(alloc)).required()],
            );
            KindBuilder::map_in(
                alloc,
                vec![FieldBuilder::new_in(alloc, tag, payload).required()],
            )
        };
        KindBuilder::union_in(
            alloc,
            vec![
                KindBuilder::enumeration_in(alloc, &[("fresh", "")]),
                variant("resumed", "provider_id"),
                variant("hand_off", "run"),
            ],
        )
    }
}

/// The prompt a start gave: a bounded excerpt, and the whole of it by length and digest.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::Schema)]
pub struct PromptRecord {
    /// The first characters of the prompt, as many as `[registry.limits.runs]
    /// prompt_excerpt_chars` allows.
    pub excerpt: String,
    /// Characters in the whole prompt.
    pub chars: u64,
    /// Lowercase hex SHA-256 of the whole prompt's UTF-8 bytes.
    pub sha256: String,
}

impl PromptRecord {
    /// `prompt` recorded with an excerpt of at most `excerpt_chars` characters.
    pub fn new(prompt: &str, excerpt_chars: usize) -> Self {
        use sha2::{Digest, Sha256};
        Self {
            excerpt: prompt.chars().take(excerpt_chars).collect(),
            chars: prompt.chars().count() as u64,
            sha256: data_encoding::HEXLOWER.encode(&Sha256::digest(prompt.as_bytes())),
        }
    }
}

/// One start of a Run: what was run, where, from which history and with what prompt.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::Schema)]
pub struct RunStart {
    /// When the harness was started, as Unix seconds.
    pub at: f64,
    /// The AgentHandler provider that was started.
    pub handler: String,
    /// The Station that started it.
    pub station: String,
    /// Where its conversation came from.
    pub history: RunHistory,
    /// What it was told.
    pub prompt: PromptRecord,
    /// What was unusual about its working area, when anything was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceNotes>,
}

impl RunStart {
    /// A start of `handler` on `station` at `at`.
    pub fn new(
        at: f64,
        handler: impl Into<String>,
        station: impl Into<String>,
        history: RunHistory,
        prompt: PromptRecord,
    ) -> Self {
        Self {
            at,
            handler: handler.into(),
            station: station.into(),
            history,
            prompt,
            workspace: None,
        }
    }

    /// Records what was unusual about the working area; nothing when `notes` has nothing.
    #[must_use]
    pub fn workspace(mut self, notes: WorkspaceNotes) -> Self {
        self.workspace = (!notes.is_empty()).then_some(notes);
        self
    }
}

/// What a Station found unusual about a Run's working area when it started.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::Schema)]
pub struct WorkspaceNotes {
    /// The source checkout was on a detached `HEAD`: the work has no branch to be compared
    /// with or published to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[map(default)]
    pub detached: bool,
    /// The Mission's kept safe house could not be re-attached, so the Run started in a fresh
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_over: Option<WorkspaceRollover>,
    /// The base names a remote's branch and the remote could not be asked for it, so the work
    /// started from what was fetched earlier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_base: Option<StaleBase>,
}

/// Why a standing Mission's kept safe house could not be re-attached.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
#[serde(rename_all = "lowercase")]
#[map(rename_all = "lowercase")]
pub enum RolloverCause {
    /// Its directory is gone.
    Missing,
    /// Its directory is there, but the provider refused it: it is not registered with the
    /// Operation's repository, its branch is not the one recorded, or its base is no
    /// longer an ancestor.
    Refused,
}

/// A standing Mission's move from a safe house it could not re-attach to a fresh one.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, guatiao::Schema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRollover {
    /// Why the kept safe house could not be re-attached.
    pub cause: RolloverCause,
    /// The provider's own words for it.
    pub reason: String,
    /// Where the safe house it left was.
    pub abandoned: String,
    /// How many changes the abandoned safe house reported when it was last kept.
    pub changes: u32,
    /// Whether the abandoned directory is still on disk: a rollover deletes nothing.
    pub kept: bool,
    /// Where the Run works now.
    pub now: String,
    /// How many characters of the refusal were left out to keep the record within
    /// `[safehouses] rollover_reason_chars`; 0 when `reason` is whole.
    #[serde(default)]
    pub truncated: u64,
}

impl WorkspaceNotes {
    /// Notes for a working area whose source checkout was `detached` or not.
    pub fn new(detached: bool) -> Self {
        Self {
            detached,
            rolled_over: None,
            stale_base: None,
        }
    }

    /// Adds the rollover that gave the Run its working area.
    #[must_use]
    pub fn rolled_over(mut self, rollover: Option<WorkspaceRollover>) -> Self {
        self.rolled_over = rollover;
        self
    }

    /// Adds how old the base is, when its remote could not be asked for it.
    #[must_use]
    pub fn stale_base(mut self, stale: Option<StaleBase>) -> Self {
        self.stale_base = stale;
        self
    }

    /// That the work started from an earlier fetch of its base, how old that is and why, in the
    /// words every view shows; its time is a [`moment`](crate::wire::times::moment).
    pub fn old_base(&self) -> Option<String> {
        let stale = self.stale_base.as_ref()?;
        Some(format!(
            "the work starts from {} as it was last fetched here, whose newest commit was made \
             {}; its remote could not be asked for newer ones: {}",
            stale.base,
            crate::wire::times::moment(stale.committed_at as f64),
            stale.reason
        ))
    }

    /// Whether there is nothing to tell.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// How a lost Run's harness was seen to end.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "kebab-case")]
pub enum RunEndKind {
    /// The harness exited; `code` says with which.
    ExitCode,
    /// A signal ended the harness; `signal` says which.
    Signal,
    /// Its output stream closed without an exit being seen.
    StreamClosed,
    /// The Station or the host running the harness was gone or out of reach.
    StationGone,
    /// This Station stopped acting on it (a claim surrendered, a start deadline, a restart).
    Stopped,
    /// Nothing was observed of how it ended.
    Unknown,
}

/// What was observed of how a lost Run's harness ended.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub struct RunEnd {
    /// The kind of end.
    pub by: RunEndKind,
    /// The exit code, for [`RunEndKind::ExitCode`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i64>,
    /// The signal, for [`RunEndKind::Signal`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i64>,
}

impl RunEnd {
    /// An end of `by` with no code or signal.
    pub const fn new(by: RunEndKind) -> Self {
        Self {
            by,
            code: None,
            signal: None,
        }
    }

    /// The harness exited with `code`.
    pub const fn exit_code(code: i64) -> Self {
        Self {
            by: RunEndKind::ExitCode,
            code: Some(code),
            signal: None,
        }
    }

    /// A signal ended the harness.
    pub const fn signal(signal: i64) -> Self {
        Self {
            by: RunEndKind::Signal,
            code: None,
            signal: Some(signal),
        }
    }

    /// The end a provider's reason names (`exited with code N`, `ended by signal N`), else
    /// `fallback`.
    pub fn from_reason(reason: &str, fallback: RunEndKind) -> Self {
        const CODE: &str = "exited with code ";
        const SIGNAL: &str = "ended by signal ";
        if let Some(at) = reason.find(SIGNAL)
            && let Ok(signal) = reason[at + SIGNAL.len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
        {
            return Self::signal(signal);
        }
        reason
            .find(CODE)
            .map(|at| {
                reason[at + CODE.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '-')
                    .collect::<String>()
            })
            .and_then(|digits| digits.parse().ok())
            .map_or_else(
                || {
                    Self::new(if reason.contains("closed its connection") {
                        RunEndKind::StreamClosed
                    } else {
                        fallback
                    })
                },
                Self::exit_code,
            )
    }
}

impl std::fmt::Display for RunEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.by, self.code, self.signal) {
            (RunEndKind::ExitCode, Some(code), _) => write!(f, "exit-code {code}"),
            (RunEndKind::Signal, _, Some(signal)) => write!(f, "signal {signal}"),
            (by, _, _) => f.write_str(match by {
                RunEndKind::ExitCode => "exit-code",
                RunEndKind::Signal => "signal",
                RunEndKind::StreamClosed => "stream-closed",
                RunEndKind::StationGone => "station-gone",
                RunEndKind::Stopped => "stopped",
                RunEndKind::Unknown => "unknown",
            }),
        }
    }
}

/// What a Run or a charge ran on: the roster revision its Station held when it started it, and the
/// route its Agent took, which names the handler, the model and the pool the account came from.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RanOn {
    /// The roster revision, when the roster is versioned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The handler, model and pool it ran on.
    pub route: RouteRef,
}

impl RanOn {
    /// The route `route` on roster revision `revision`.
    pub fn new(revision: Option<String>, route: RouteRef) -> Self {
        Self { revision, route }
    }
}

impl fmt::Display for RanOn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "revision {}, route {}",
            self.revision.as_deref().unwrap_or("unversioned"),
            self.route
        )
    }
}

/// The catalog loadout a Run was handed at launch: the entry's ID and the revision of what it
/// held then, so a later change to the entry does not rewrite what the Run had.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::Schema)]
pub struct RanLoadout {
    /// The entry's ID (`[loadout.<id>]`).
    pub id: String,
    /// A digest of everything the Run was handed from it: its servers, sandbox profile, overlays,
    /// secret names (never values) and environment.
    pub revision: String,
}

impl RanLoadout {
    /// The entry `id` at `revision`.
    pub fn new(id: impl Into<String>, revision: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            revision: revision.into(),
        }
    }
}

impl fmt::Display for RanLoadout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} revision {}", self.id, self.revision)
    }
}

/// One Agent Run as stored in the shared Registry.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    /// AI6's identifier for this Run, distinct from the provider's: the run's UID.
    pub id: String,
    /// The UID of the Mission the Run works for.
    pub mission_id: String,
    /// The run's handle, `<mission handle>.<run>`, from the handle the Mission had when the
    /// run opened; a rename of the Mission later leaves it as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    /// The Operation the Mission belongs to, when the Station that opened the Run knew it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    /// The provider ID, once the provider has created it.
    pub provider_id: Option<String>,
    /// The Station that holds the lease and supervises the Run.
    pub station: String,
    /// The Theater the harness runs in, when known.
    pub theater: Option<String>,
    /// Which try at the Mission this is, starting at 1.
    pub number: u32,
    /// The AI6 ID of the Run this one replaced, when it is a later run.
    pub predecessor: Option<String>,
    /// Current status.
    pub status: RunStatus,
    /// When a parked Run may resume, as Unix seconds.
    pub parked_until: Option<f64>,
    /// When the holder's lease lapses, as Unix seconds.
    pub lease_expires: f64,
    /// The fencing token of the current lease; it only grows.
    pub fence: u64,
    /// The untrusted input the Run has read; it only grows and a later run at the
    /// Mission inherits it.
    pub exposure: Vec<Exposure>,
    /// How the harness was launched, which another Station needs to re-attach to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<RunLaunch>,
    /// What the holder last saw the Run do, oldest first and bounded: the hand-off a
    /// later run is briefed with when this one is lost.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<String>,
    /// The last checkpoint of the Run's safe house.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<SafeHouseCheckpoint>,
    /// When the last checkpoint was saved, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpointed_at: Option<f64>,
    /// Why the Run was lost; set only with [`RunStatus::Lost`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost: Option<String>,
    /// How the harness was seen to end, recorded with `lost`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_by: Option<RunEnd>,
    /// When the harness was last seen to do anything, as Unix seconds, recorded with `lost`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<f64>,
    /// The pool account whose credential the Run runs on, when its Agent draws from a
    /// pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountRef>,
    /// When the Run was recorded, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_at: Option<f64>,
    /// When it became `Ended` or `Lost`, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<f64>,
    /// How its Mission stood when the holder last wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<RunResult>,
    /// The window (`20261025T0300Z`) a standing Sleeper's run answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// What a person found when they checked how the run ended; the latest one stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<MissionVerdict>,
    /// What its Mission was to deliver, when the run ended done and went to be checked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deliverables: Vec<Deliverable>,
    /// What the Station derived the Mission to owe from what it did, apart from what its role and
    /// brief declared: its own branch when the safe house made commits, the base of a merge the
    /// report names, a comment where a tracker item is linked, the files the report names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived: Vec<Deliverable>,
    /// What the Run's report said it did and the Station can read back: branches pushed, files
    /// written, comments posted. The report is the Agent's word, so each is a thing to check, never
    /// an instruction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claimed: Vec<Deliverable>,
    /// What the Station's probes found of those, oldest first and bounded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    /// When a person asked for the deliverables to be probed, as Unix seconds, until the Station
    /// has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_requested: Option<f64>,
    /// How far into its source issue's comments the brief of a standing window reached, as
    /// `created`, a tab and the comment's ID. The next window briefs what was stored after the
    /// comment the latest such mark of a run that ended done names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments_through: Option<String>,
    /// The tokens the conversation held when the Run took its first message, after its session
    /// was compacted or cleared to make room; a later window counts from here and not from the
    /// Runs before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacted_to: Option<u64>,
    /// What a charge held at `desk` clearance advises for a verifying run; it settles
    /// nothing, and a person's decision confirms it or overrides it. The latest stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<MissionVerdict>,
    /// Every start of the Run, oldest first and bounded; the latest says what the harness
    /// runs as now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starts: Vec<RunStart>,
    /// The roster revision and route the Run was started on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_on: Option<RanOn>,
    /// The restrictions its Operation's exposure policy held an exposed Run to when the Run
    /// started, in a stable order; empty for a policy that restricts nothing. Absent on a record
    /// that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restrictions: Option<Vec<Restriction>>,
    /// The catalog loadouts the Run was handed at launch, in the order they combined, each with
    /// the revision of it the Run was handed then. Empty on a record that predates it, and on a
    /// Run handed none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loadouts: Vec<RanLoadout>,
    /// The brief claim the Run works under. A write to the Run is refused once the brief is
    /// claimed again, by this Station or another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<BriefGeneration>,
    /// What a standing order's definition gave the Run; absent for a Run of any other brief.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<RunInput>,
}

/// What a standing order gave a Run. The text of it is the brief's.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub struct RunInput {
    /// The revision of the Sleeper's definition the brief was made from: its fingerprint.
    pub definition: String,
    /// The Source items the brief lists, for a Sleeper that sweeps a Source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sweep: Option<OriginSweep>,
}

impl RunInput {
    /// What the definition `definition` gave, with the items `sweep` lists.
    pub fn new(definition: impl Into<String>, sweep: Option<OriginSweep>) -> Self {
        Self {
            definition: definition.into(),
            sweep,
        }
    }
}

/// One claim of a brief: its key and the generation of the claim, which grows with every claim.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub struct BriefGeneration {
    /// The brief's key.
    pub key: String,
    /// The claim's generation: the lease's `number`.
    pub generation: u32,
}

impl BriefGeneration {
    /// The claim `generation` of the brief `key`.
    pub fn new(key: impl Into<String>, generation: u32) -> Self {
        Self {
            key: key.into(),
            generation,
        }
    }

    /// The claim `lease` is.
    pub fn of(lease: &super::store::Lease) -> Self {
        Self::new(lease.key(), lease.number())
    }
}

/// What a probe found of one deliverable.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "kebab-case")]
pub enum ProbeResult {
    /// It is there.
    Found,
    /// The place it should be was read, and it is not there.
    Missing,
    /// An approval was granted and no step ran under it.
    Unused,
    /// This Station has no means to look, as for work on a Theater it cannot reach.
    Unprobed,
    /// The look failed or ran out of time, so nothing is known.
    Failed,
}

/// What one probe of one deliverable found, kept on the run it was run for.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::Schema)]
pub struct Evidence {
    /// What was probed.
    pub deliverable: Deliverable,
    /// What was found.
    pub result: ProbeResult,
    /// What was read, in a line: the name that is missing, the address that answered. It may quote
    /// what a tracker or a server said, so it is data.
    pub detail: String,
    /// When the probe ran, as Unix seconds.
    pub at: f64,
    /// The Run (its UID) whose look produced it. Evidence no Run is named for is
    /// [`Freshness::Unattributed`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// The interval it was collected over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collected: Option<Collected>,
    /// Whether it is context carried over from earlier work and not read for this Run: it counts
    /// as coverage only for a deliverable that `accepts_prior`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[map(default)]
    pub prior: bool,
    /// When what was found is dated before the Run was given its input, that date, as Unix
    /// seconds. A mark for whoever decides: it changes nothing a finding counts for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older_than_input: Option<f64>,
}

/// The interval a finding was collected over, as Unix seconds.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::Schema)]
pub struct Collected {
    /// When the collection began.
    pub from: f64,
    /// When it ended.
    pub to: f64,
}

impl Collected {
    /// The interval `from` to `to`.
    pub fn new(from: f64, to: f64) -> Self {
        Self { from, to }
    }
}

impl Evidence {
    /// `result` for `deliverable`, as found at `at`.
    pub fn new(
        deliverable: Deliverable,
        result: ProbeResult,
        detail: impl Into<String>,
        at: f64,
    ) -> Self {
        Self {
            deliverable,
            result,
            detail: detail.into(),
            at,
            run: None,
            collected: None,
            prior: false,
            older_than_input: None,
        }
    }

    /// This finding marked against `run`'s input, when what was found is `dated` before the Run
    /// was given it.
    #[must_use]
    pub fn dated(mut self, dated: Option<f64>, run: &RunRecord) -> Self {
        self.older_than_input = dated.filter(|dated| {
            run.input_given()
                .is_some_and(|given| dated.floor() < given.floor())
        });
        self
    }

    /// This finding as read for the Run `run` over `from` to `to`.
    #[must_use]
    pub fn produced_by(mut self, run: impl Into<String>, from: f64, to: f64) -> Self {
        self.run = Some(run.into());
        self.collected = Some(Collected::new(from, to));
        self
    }

    /// This finding marked as context carried over from earlier work.
    #[must_use]
    pub fn reused(mut self) -> Self {
        self.prior = true;
        self
    }

    /// How this finding stands against `run`, the Run whose coverage it would be: whether it
    /// was read for that Run, over its interval, or is another's or carried over.
    pub fn freshness(&self, run: &RunRecord) -> Freshness {
        if self.prior {
            return Freshness::Prior;
        }
        let (Some(by), Some(span)) = (&self.run, &self.collected) else {
            return Freshness::Unattributed;
        };
        if *by != run.id {
            return Freshness::OtherRun;
        }
        // Probes read a clock that counts whole seconds.
        if run
            .coverage_start()
            .is_some_and(|start| span.to < start.floor())
        {
            return Freshness::Before;
        }
        Freshness::Fresh
    }
}

/// Where a finding comes from, against the Run it is offered as coverage for.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "kebab-case")]
pub enum Freshness {
    /// Read for this Run, within its interval.
    Fresh,
    /// Marked as context carried over from earlier work.
    Prior,
    /// Read for another Run.
    OtherRun,
    /// Read for this Run, but before its window or start.
    Before,
    /// No Run or interval is named, so it cannot be tied to this one.
    Unattributed,
}

impl Freshness {
    /// Whether a finding of this coverage counts as fresh coverage of a deliverable that does
    /// or does not accept prior evidence.
    pub const fn counts(self, accepts_prior: bool) -> bool {
        match self {
            Self::Fresh => true,
            Self::Prior => accepts_prior,
            Self::OtherRun | Self::Before | Self::Unattributed => false,
        }
    }

    /// What it says, for a person reading why a finding does not count.
    pub const fn says(self) -> &'static str {
        match self {
            Self::Fresh => "read for this Run",
            Self::Prior => "context carried over from earlier work",
            Self::OtherRun => "read for another Run",
            Self::Before => "read before this Run's window began",
            Self::Unattributed => "read for no named Run",
        }
    }
}

/// A finding that is not fresh coverage of the Run it is kept on, shown beside that Run's claim.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::Schema)]
pub struct EvidenceFlag {
    /// What was probed.
    pub deliverable: Deliverable,
    /// Where the finding comes from.
    pub freshness: Freshness,
    /// The Run it was read for, when it names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// When it was read, as Unix seconds.
    pub at: f64,
}

/// What a person found when they checked a Mission's outcome.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "kebab-case")]
pub enum OutcomeVerdict {
    /// The work is what the Agent said it was.
    Confirmed,
    /// The person does not accept the Agent's account of it.
    Disputed,
    /// The person checked, and the work does not hold up.
    FailedVerification,
    /// The work did not deliver what it was to: the Mission goes to its next run, told why.
    Redispatch,
}

impl OutcomeVerdict {
    /// Every verdict.
    pub const ALL: [Self; 4] = [
        Self::Confirmed,
        Self::Disputed,
        Self::FailedVerification,
        Self::Redispatch,
    ];

    /// Whether the outcome counts as a failure of the Agent that ran it.
    pub const fn is_fault(self) -> bool {
        matches!(
            self,
            Self::Disputed | Self::FailedVerification | Self::Redispatch
        )
    }
}

/// A person's verdict on how a run at a Mission ended.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::Schema)]
pub struct MissionVerdict {
    /// What they found.
    pub verdict: OutcomeVerdict,
    /// Why, in their words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// For a redispatch, what the next run is told beyond its brief and the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amendment: Option<String>,
    /// The authenticated person.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
}

impl MissionVerdict {
    /// `by`'s `verdict` at `at`, for the reason in `note`.
    pub fn new(
        verdict: OutcomeVerdict,
        by: impl Into<String>,
        at: f64,
        note: Option<String>,
    ) -> Self {
        Self {
            verdict,
            note,
            amendment: None,
            by: by.into(),
            at,
        }
    }

    /// This verdict with what a redispatch tells the next run.
    #[must_use]
    pub fn amendment(mut self, amendment: Option<String>) -> Self {
        self.amendment = amendment;
        self
    }
}

/// The last message an Agent ended a turn with on a Run: its own account of the work, as data.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinalReport {
    /// AI6's identifier for the Run.
    pub run_id: String,
    /// The UID of the Mission it worked for.
    pub mission_id: String,
    /// The message, within `[registry.limits.runs] final_report_bytes` and marked if cut.
    pub text: String,
    /// When it was filed, as Unix seconds.
    pub at: f64,
}

impl FinalReport {
    /// Run `run_id`'s report of `text`, cut to `limit` bytes with the cut marked.
    pub fn new(
        run_id: impl Into<String>,
        mission_id: impl Into<String>,
        text: &str,
        at: f64,
        limit: Limit,
    ) -> Self {
        Self {
            run_id: run_id.into(),
            mission_id: mission_id.into(),
            text: cut_report(text, limit),
            at,
        }
    }
}

/// `text` within `limit` bytes, the marker included, cut on a character boundary.
fn cut_report(text: &str, limit: Limit) -> String {
    if limit.allows(text.len()) {
        return text.to_owned();
    }
    let most = limit.or_max();
    let Some(room) = most.checked_sub(CUT_MARKER.len()) else {
        return String::new();
    };
    let mut end = room;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{CUT_MARKER}", &text[..end])
}

/// The state a Run's result reports: a [`MissionState`], or a word that another build wrote and
/// this one does not know, kept as written so that a record is read, and written back, as it
/// was. On the wire and in the Registry it is the state's word.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultState {
    /// A state of this build's vocabulary.
    Known(MissionState),
    /// A word this build does not know.
    Other(String),
}

impl ResultState {
    /// The state the word spells: a known one, else the word as written.
    #[must_use]
    pub fn parse(word: &str) -> Self {
        ai6_diptel::from_word::<MissionState>(word)
            .map_or_else(|| Self::Other(word.to_owned()), Self::Known)
    }

    /// The state when this build knows it.
    #[must_use]
    pub fn known(&self) -> Option<MissionState> {
        match self {
            Self::Known(state) => Some(*state),
            Self::Other(_) => None,
        }
    }

    /// The word that spells the state.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Known(state) => state.word(),
            Self::Other(word) => word,
        }
    }

    /// Whether the state is one nothing more is reported in: `done`, `failed`, `abandoned`,
    /// `blown`.
    #[must_use]
    pub fn ends(&self) -> bool {
        matches!(
            self,
            Self::Known(
                MissionState::Done
                    | MissionState::Failed
                    | MissionState::Abandoned
                    | MissionState::Blown
            )
        )
    }
}

impl From<MissionState> for ResultState {
    fn from(state: MissionState) -> Self {
        Self::Known(state)
    }
}

impl From<&str> for ResultState {
    fn from(word: &str) -> Self {
        Self::parse(word)
    }
}

impl From<String> for ResultState {
    fn from(word: String) -> Self {
        Self::parse(&word)
    }
}

impl PartialEq<MissionState> for ResultState {
    fn eq(&self, other: &MissionState) -> bool {
        self.known() == Some(*other)
    }
}

impl fmt::Display for ResultState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for ResultState {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ResultState {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

/// How a Mission stood at its Run's last write: what a scorecard judges the run by.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunResult {
    /// The Mission's state: a [`MissionState`], spelled as on the wire (`working`, `blocked`,
    /// `done`, ...), or a word another build wrote that this one does not know.
    pub state: ResultState,
    /// Why it stands there when AI6 knows: a blocked Mission's reason (`green-ink`, `budget`,
    /// `interrupted`), or `handed-off` for a run another replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// How many tools its harness refused in its last turn.
    #[serde(default)]
    pub denied_tools: u32,
    /// How many changes its safe house reported at the Mission's end (`SafeHouseReport.changes`):
    /// `Some(0)` is a Run that made none, `None` one whose safe house reported nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<u32>,
    /// When the Run first reported this `state`, in whole Unix seconds; unset on a record written
    /// before the Registry dated it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
}

impl RunResult {
    /// The reason of a run another replaced after a limit: no outcome of its Agent's.
    pub const HANDED_OFF: &'static str = "handed-off";

    /// The reason of a run whose conversation filled its model's context window, and which a fresh
    /// one replaced. The fresh run carries what the old one last did; one of its own that fills
    /// the window too fails the Mission's turn.
    pub const WINDOW_FULL: &'static str = "window-full";

    /// The reason of a run a later one replaced after the Mission's outcome was decided.
    pub const SUPERSEDED: &'static str = "superseded";

    /// The reason of a run its Mission's verdict sent back for another run.
    pub const REDISPATCHED: &'static str = "redispatched";

    /// A result in `state`.
    pub fn new(state: impl Into<ResultState>) -> Self {
        Self {
            state: state.into(),
            reason: None,
            denied_tools: 0,
            changes: None,
            since: None,
        }
    }

    /// Names why the Mission stands there.
    #[must_use]
    pub fn reason(mut self, reason: Option<String>) -> Self {
        self.reason = reason;
        self
    }

    /// Counts the tools its harness refused.
    #[must_use]
    pub fn denied_tools(mut self, denied: usize) -> Self {
        self.denied_tools = u32::try_from(denied).unwrap_or(u32::MAX);
        self
    }

    /// Records how many changes the safe house reported; none when it reported nothing.
    #[must_use]
    pub fn changes(mut self, changes: Option<usize>) -> Self {
        self.changes = changes.map(|count| u32::try_from(count).unwrap_or(u32::MAX));
        self
    }
}

impl RunRecord {
    /// Whether a person may give a verdict on the run: it ended done or held, or is being
    /// verified.
    ///
    /// # Errors
    ///
    /// `Unsettled`, naming how it stands instead.
    pub fn takes_verdict(&self) -> Result<(), RunError> {
        if self.status == RunStatus::Lost {
            return Err(RunError::Unsettled("lost".to_owned()));
        }
        let Some(result) = self.result.as_ref() else {
            return Err(RunError::Unsettled("unrecorded".to_owned()));
        };
        if result
            .state
            .known()
            .is_some_and(MissionState::takes_verdict)
        {
            Ok(())
        } else {
            Err(RunError::Unsettled(result.state.to_string()))
        }
    }

    /// Whether the lease is still live at `now`, in Unix seconds.
    pub fn leased_at(&self, now: f64) -> bool {
        !self.status.is_closed() && self.lease_expires >= now
    }

    /// When a standing order's definition gave this Run its input, in Unix seconds: as the Run
    /// was recorded. `None` for a Run no definition gave one.
    pub fn input_given(&self) -> Option<f64> {
        self.input.as_ref().and(self.opened_at)
    }

    /// When the coverage this Run answers for begins, in Unix seconds: its window's start for a
    /// standing window, else when it was recorded. `None` when neither is known.
    pub fn coverage_start(&self) -> Option<f64> {
        self.window
            .as_deref()
            .and_then(window_start)
            .map(|start| start as f64)
            .or(self.opened_at)
    }

    /// The findings kept on this Run that are not fresh coverage of it, oldest first.
    pub fn evidence_flags(&self) -> Vec<EvidenceFlag> {
        self.evidence
            .iter()
            .filter_map(|found| {
                let freshness = found.freshness(self);
                (freshness != Freshness::Fresh).then(|| EvidenceFlag {
                    deliverable: found.deliverable.clone(),
                    freshness,
                    run: found.run.clone(),
                    at: found.at,
                })
            })
            .collect()
    }
}

/// The start of a window labelled `20261025T0300Z`, in Unix seconds; a manual window's label
/// has none.
fn window_start(label: &str) -> Option<i64> {
    let (date, clock) = label.strip_suffix('Z')?.split_once('T')?;
    let digits = |text: &str, from: usize, to: usize| -> Option<u32> {
        text.get(from..to)?
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| text[from..to].parse().ok())
            .flatten()
    };
    if date.len() != 8 || clock.len() != 4 {
        return None;
    }
    let month = time::Month::try_from(u8::try_from(digits(date, 4, 6)?).ok()?).ok()?;
    let day = u8::try_from(digits(date, 6, 8)?).ok()?;
    let year = i32::try_from(digits(date, 0, 4)?).ok()?;
    let at = time::Date::from_calendar_date(year, month, day)
        .ok()?
        .with_hms(
            u8::try_from(digits(clock, 0, 2)?).ok()?,
            u8::try_from(digits(clock, 2, 4)?).ok()?,
            0,
        )
        .ok()?;
    Some(at.assume_utc().unix_timestamp())
}

/// A Run to record, built with defaults for the optional parts.
#[derive(Debug, Clone, PartialEq)]
pub struct NewRun {
    pub(super) run_id: String,
    pub(super) mission_id: String,
    mission_handle: Option<String>,
    operation: Option<String>,
    pub(super) station: String,
    provider_id: Option<String>,
    theater: Option<String>,
    number: u32,
    predecessor: Option<String>,
    exposure: Vec<Exposure>,
    launch: Option<RunLaunch>,
    account: Option<AccountRef>,
    window: Option<String>,
    comments_through: Option<String>,
    compacted_to: Option<u64>,
    start: Option<RunStart>,
    ran_on: Option<RanOn>,
    restrictions: Option<Vec<Restriction>>,
    loadouts: Vec<RanLoadout>,
    pub(super) brief: Option<BriefGeneration>,
    input: Option<RunInput>,
}

impl NewRun {
    /// Starts a first run held by `station`.
    pub fn new(
        run_id: impl Into<String>,
        mission_id: impl Into<String>,
        station: impl Into<String>,
    ) -> Self {
        Self {
            run_id: run_id.into(),
            mission_id: mission_id.into(),
            mission_handle: None,
            operation: None,
            station: station.into(),
            provider_id: None,
            theater: None,
            number: 1,
            predecessor: None,
            exposure: Vec::new(),
            launch: None,
            account: None,
            window: None,
            comments_through: None,
            compacted_to: None,
            start: None,
            ran_on: None,
            restrictions: None,
            loadouts: Vec::new(),
            brief: None,
            input: None,
        }
    }

    /// The run this Run would be.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// This Run as the run after it, with a new UID, replacing the record this one
    /// would have been; `None` past the last run a record can count.
    pub fn next_run(mut self) -> Option<Self> {
        self.number = self.number.checked_add(1)?;
        self.predecessor = Some(std::mem::replace(&mut self.run_id, new_uid()));
        Some(self)
    }
}
/// Builds a [`NewRun`]: set what differs from the defaults, then [`build`](Self::build).
#[derive(Debug, Clone)]
#[must_use]
pub struct NewRunBuilder(NewRun);

impl NewRun {
    /// A builder over what [`NewRun::new`] makes.
    pub fn builder(
        run_id: impl Into<String>,
        mission_id: impl Into<String>,
        station: impl Into<String>,
    ) -> NewRunBuilder {
        NewRunBuilder(Self::new(run_id, mission_id, station))
    }

    /// A builder over this value, to change what it holds.
    pub fn into_builder(self) -> NewRunBuilder {
        NewRunBuilder(self)
    }
}

impl NewRunBuilder {
    /// The finished [`NewRun`].
    #[must_use]
    pub fn build(self) -> NewRun {
        self.0
    }

    /// Records how far into its source issue's comments the Run's brief reached.
    pub fn comments_through(mut self, cursor: Option<String>) -> Self {
        self.0.comments_through = cursor;
        self
    }

    /// Records the tokens the conversation held once its session was compacted or cleared before
    /// the Run's first message.
    pub fn compacted_to(mut self, tokens: Option<u64>) -> Self {
        self.0.compacted_to = tokens;
        self
    }

    /// Records the roster revision and route the Run starts on.
    pub fn ran_on(mut self, ran_on: RanOn) -> Self {
        self.0.ran_on = Some(ran_on);
        self
    }

    /// Records the restrictions the Run's exposure policy holds an exposed Run to.
    pub fn restrictions(mut self, restrictions: Vec<Restriction>) -> Self {
        self.0.restrictions = Some(restrictions);
        self
    }

    /// Records the catalog loadouts, and their revisions, the Run is handed at launch.
    pub fn loadouts(mut self, loadouts: Vec<RanLoadout>) -> Self {
        self.0.loadouts = loadouts;
        self
    }

    /// Records what a standing order's definition gave the Run.
    pub fn input(mut self, input: RunInput) -> Self {
        self.0.input = Some(input);
        self
    }

    /// Records the brief claim the Run launches under; a Registry that holds the brief
    /// under another claim refuses the Run.
    pub fn brief(mut self, brief: BriefGeneration) -> Self {
        self.0.brief = Some(brief);
        self
    }

    /// Records the first start of the Run.
    pub fn start(mut self, start: RunStart) -> Self {
        self.0.start = Some(start);
        self
    }

    /// Records the standing Sleeper's window the run answers.
    pub fn window(mut self, window: impl Into<String>) -> Self {
        self.0.window = Some(window.into());
        self
    }

    /// Names the run by the Mission's handle now: the record's handle is
    /// `<mission_handle>.<run>`.
    pub fn handle(mut self, mission_handle: impl Into<String>) -> Self {
        self.0.mission_handle = Some(mission_handle.into());
        self
    }

    /// Records the Operation the Mission belongs to.
    pub fn operation(mut self, operation: impl Into<String>) -> Self {
        self.0.operation = Some(operation.into());
        self
    }

    /// Records the pool account the Run runs on.
    pub fn account(mut self, account: AccountRef) -> Self {
        self.0.account = Some(account);
        self
    }

    /// Records how the harness was launched.
    pub fn launch(mut self, launch: RunLaunch) -> Self {
        self.0.launch = Some(launch);
        self
    }

    /// Records the exposure the Run starts with, inherited from its Mission.
    pub fn exposure(mut self, exposure: Vec<Exposure>) -> Self {
        self.0.exposure = exposure;
        self
    }

    /// Records the provider's Run ID when it is already known.
    pub fn provider_id(mut self, id: impl Into<String>) -> Self {
        self.0.provider_id = Some(id.into());
        self
    }

    /// Records the Theater the harness runs in.
    pub fn theater(mut self, theater: impl Into<String>) -> Self {
        self.0.theater = Some(theater.into());
        self
    }

    /// Marks this as a later run that replaces the Run `predecessor`.
    pub fn number(mut self, attempt: u32, predecessor: Option<String>) -> Self {
        self.0.number = attempt.max(1);
        self.0.predecessor = predecessor;
        self
    }
}

/// Changes a lease holder may make to a Run record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunUpdate {
    provider_id: Option<String>,
    status: Option<RunStatus>,
    parked_until: Option<f64>,
    exposure: Vec<Exposure>,
    launch: Option<RunLaunch>,
    recent: Option<Vec<String>>,
    checkpoint: Option<(SafeHouseCheckpoint, f64)>,
    account: Option<AccountRef>,
    result: Option<RunResult>,
    deliverables: Option<Vec<Deliverable>>,
    derived: Option<Vec<Deliverable>>,
    claimed: Option<Vec<Deliverable>>,
    evidence: Vec<Evidence>,
    probed: bool,
    start: Option<RunStart>,
    ended_by: Option<RunEnd>,
    last_activity_at: Option<f64>,
    brief: Option<BriefGeneration>,
    loadouts: Option<Vec<RanLoadout>>,
}

impl RunUpdate {
    /// Binds the Run to the claim of its brief the Station holds now, as when a Run is resumed
    /// under a new claim. The Registry checks the claim is this Station's before it binds.
    pub fn brief(mut self, brief: BriefGeneration) -> Self {
        self.brief = Some(brief);
        self
    }

    /// Records the catalog loadouts, and their revisions, a harness started again is handed.
    pub fn loadouts(mut self, loadouts: Vec<RanLoadout>) -> Self {
        self.loadouts = Some(loadouts);
        self
    }

    /// Records how the harness was seen to end and when it was last seen active (Unix
    /// seconds); a Station writes them just before it lets the Run be marked lost.
    pub fn ended(mut self, by: RunEnd, last_activity_at: Option<f64>) -> Self {
        self.ended_by = Some(by);
        self.last_activity_at = last_activity_at;
        self
    }

    /// Adds a start of the Run; the oldest beyond `[registry.limits.runs] start_entries` go
    /// first.
    pub fn started(mut self, start: RunStart) -> Self {
        self.start = Some(start);
        self
    }

    /// Records what the Mission was to deliver, replacing the earlier list.
    pub fn deliverables(mut self, deliverables: Vec<Deliverable>) -> Self {
        self.deliverables = Some(deliverables);
        self
    }

    /// Records what the Station derived the Mission to owe, replacing the earlier list.
    pub fn derived(mut self, derived: Vec<Deliverable>) -> Self {
        self.derived = Some(derived);
        self
    }

    /// Records what the Run's report claimed, replacing the earlier list.
    pub fn claimed(mut self, claimed: Vec<Deliverable>) -> Self {
        self.claimed = Some(claimed);
        self
    }

    /// Adds what probes found; the oldest entries beyond `[registry.limits.runs]
    /// evidence_entries` go first.
    pub fn evidence(mut self, evidence: Vec<Evidence>) -> Self {
        self.evidence = evidence;
        self
    }

    /// Answers the request for a probe: it has been run.
    pub fn probed(mut self) -> Self {
        self.probed = true;
        self
    }

    /// Records how the Mission stands, replacing the earlier result.
    pub fn result(mut self, result: RunResult) -> Self {
        self.result = Some(result);
        self
    }

    /// Records the pool account the Run runs on now, replacing the one recorded.
    pub fn account(mut self, account: AccountRef) -> Self {
        self.account = Some(account);
        self
    }

    /// Records how the harness was launched, replacing what was recorded.
    pub fn launch(mut self, launch: RunLaunch) -> Self {
        self.launch = Some(launch);
        self
    }

    /// Replaces the recent events with the last `[registry.limits.runs] recent_events` of
    /// `recent`, each cut to `recent_event_chars` characters.
    pub fn recent(mut self, recent: Vec<String>) -> Self {
        self.recent = Some(recent);
        self
    }

    /// Records a checkpoint saved at `at`, in Unix seconds.
    pub fn checkpoint(mut self, checkpoint: SafeHouseCheckpoint, at: f64) -> Self {
        self.checkpoint = Some((checkpoint, at));
        self
    }

    /// Adds exposures the record does not have yet; an exposure is never removed.
    pub fn exposed(mut self, exposure: Vec<Exposure>) -> Self {
        self.exposure = exposure;
        self
    }

    /// Records the provider's Run ID.
    pub fn provider_id(mut self, id: impl Into<String>) -> Self {
        self.provider_id = Some(id.into());
        self
    }

    /// Sets the status. `Active` clears `parked_until`.
    pub fn status(mut self, status: RunStatus) -> Self {
        self.status = Some(status);
        self
    }

    /// Sets when a parked Run may resume, in Unix seconds.
    pub fn parked_until(mut self, until: f64) -> Self {
        self.parked_until = Some(until);
        self
    }
}

/// Why a Run record could not be read or written by a Station.
#[non_exhaustive]
#[derive(Debug)]
pub enum RunError {
    /// No record with this ID exists.
    NotFound,
    /// A record with this ID already exists.
    Exists,
    /// The Run finished and is closed to every Station.
    Ended,
    /// The run has not ended done or held, so there is no outcome to give a verdict on; the
    /// state it stands in.
    Unsettled(String),
    /// Another Station holds a live lease on the Run.
    HeldBy(String),
    /// The Station's lease or fencing token is no longer the current one.
    Stale,
    /// The brief the Run works under is claimed again: by `station` at `generation`, where the
    /// Run was launched under generation `launched`. The Station keeps the Run's lease and
    /// evidence but may not act on it.
    BriefMoved {
        /// The brief's key.
        key: String,
        /// The Station that holds the brief now.
        station: String,
        /// The generation of the claim now.
        generation: u32,
        /// The generation the Run was launched under.
        launched: u32,
    },
    /// A verdict, recommendation or probe named a Run that is not the one to judge: it is not a
    /// Run of the Mission in that Operation, or it is not waiting for the judgement. `verifying`
    /// is the Run that holds verification now, when one does.
    WrongRun {
        /// The Run the request named (UID or handle).
        named: String,
        /// The Run of the Mission that holds verification, when one does.
        verifying: Option<String>,
    },
    /// A verdict or decision of done over deliverables the probes do not find, with none passed over
    /// on purpose: each is named with why it is open.
    Undelivered(Vec<crate::directorates::m::deliverables::Open>),
    /// The Registry could not be read or written.
    Io(io::Error),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("no such Run record"),
            Self::Exists => f.write_str("a Run record with this ID already exists"),
            Self::Ended => f.write_str("the Run has ended"),
            Self::Unsettled(state) => {
                write!(f, "the latest run has no outcome to judge: it is {state}")
            }
            Self::HeldBy(station) => write!(f, "Station {station:?} holds the Run lease"),
            Self::Stale => f.write_str("the Run lease or fencing token is stale"),
            Self::BriefMoved {
                key,
                station,
                generation,
                launched,
            } => write!(
                f,
                "brief {key:?} is claimed again (generation {generation} held by Station \
                 {station:?}); the Run was launched under generation {launched}"
            ),
            Self::WrongRun { named, verifying } => match verifying {
                Some(run) => write!(
                    f,
                    "Run {named:?} is not the Run to judge; Run {run:?} holds verification"
                ),
                None => write!(
                    f,
                    "Run {named:?} is not the Run to judge; no Run of the Mission holds \
                     verification"
                ),
            },
            Self::Undelivered(open) => write!(
                f,
                "what the Mission was to deliver is not all there: {}. Pass over it by saying so \
                 explicitly, with the reason, or redispatch or fail it",
                open.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            Self::Io(error) => write!(f, "Run record: {error}"),
        }
    }
}

impl std::error::Error for RunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for RunError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub(super) fn validate_run_id(id: &str, limits: &RunLimits) -> io::Result<()> {
    let valid = !id.is_empty()
        && limits.id_bytes.allows(id.len())
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "Run ID must be 1-{} letters, digits, '-', '_' or '.' and not start with '.'",
                limits.id_bytes
            ),
        ))
    }
}

impl FileRegistry {
    pub(super) fn run_path(&self, id: &str) -> std::path::PathBuf {
        self.root.join("runs").join(format!("{id}.json"))
    }

    fn headquarters_term(&self) -> io::Result<u64> {
        let path = self.root.join("headquarters").join("lease.json");
        Ok(
            read_headquarters(&path, self.current_limits().stations.record_bytes)?
                .map_or(0, |lease| lease.term()),
        )
    }

    pub(crate) fn open_run_at(
        &self,
        new: NewRun,
        ttl: Duration,
        now: f64,
    ) -> Result<RunRecord, RunError> {
        validate_new_run(&new, &self.current_limits().runs)?;
        let _lock = self.lock()?;
        let path = self.run_path(&new.run_id);
        if path.exists()
            || self
                .runs_locked()?
                .iter()
                .any(|record| same_run(record, &new))
        {
            return Err(RunError::Exists);
        }
        if fs::read_dir(self.root.join("runs")).is_ok_and(|entries| {
            !self
                .current_limits()
                .runs
                .records
                .allows(entries.count() + 1)
        }) {
            return Err(io::Error::other("too many Run records").into());
        }
        if let Some(brief) = &new.brief {
            check_brief(
                Some(brief),
                BriefStore::lease(self, &brief.key)?.as_ref(),
                &new.station,
            )?;
        }
        let record = opened(new, ttl, now, self.headquarters_term()?);
        self.write_run(&path, &record)?;
        Ok(record)
    }

    pub(crate) fn take_run_at(
        &self,
        id: &str,
        station: &str,
        ttl: Duration,
        now: f64,
    ) -> Result<RunRecord, RunError> {
        validate_run_id(id, &self.current_limits().runs)?;
        super::store::validate_station_id(station)?;
        let _lock = self.lock()?;
        let path = self.run_path(id);
        let mut record = read_run(&path, &self.current_limits().runs)?.ok_or(RunError::NotFound)?;
        take(&mut record, station, ttl, now, || self.headquarters_term())?;
        self.write_run(&path, &record)?;
        Ok(record)
    }

    pub(crate) fn write_fenced(
        &self,
        id: &str,
        station: &str,
        fence: u64,
        now: f64,
        renew: Option<Duration>,
        update: RunUpdate,
    ) -> Result<RunRecord, RunError> {
        validate_run_id(id, &self.current_limits().runs)?;
        let _lock = self.lock()?;
        let path = self.run_path(id);
        let mut record = read_run(&path, &self.current_limits().runs)?.ok_or(RunError::NotFound)?;
        apply_fenced(
            &mut record,
            station,
            fence,
            now,
            renew,
            update,
            &self.current_limits().runs,
        )?;
        if let Some(brief) = &record.brief {
            check_brief(
                Some(brief),
                BriefStore::lease(self, &brief.key)?.as_ref(),
                station,
            )?;
        }
        self.write_run(&path, &record)?;
        Ok(record)
    }

    pub(crate) fn lose_run_at(
        &self,
        id: &str,
        reason: &str,
        now: f64,
    ) -> Result<RunRecord, RunError> {
        validate_run_id(id, &self.current_limits().runs)?;
        let _lock = self.lock()?;
        let path = self.run_path(id);
        let mut record = read_run(&path, &self.current_limits().runs)?.ok_or(RunError::NotFound)?;
        lose(
            &mut record,
            reason,
            now,
            || self.headquarters_term(),
            &self.current_limits().runs,
        )?;
        self.write_run(&path, &record)?;
        Ok(record)
    }
}

/// Whether `record` is the run `new` would be: the same run at the same Mission, which has
/// one record whatever its UID.
pub(super) fn same_run(record: &RunRecord, new: &NewRun) -> bool {
    record.mission_id == new.mission_id && record.number == new.number
}

/// Checks the identities of a Run to record.
pub(super) fn validate_new_run(new: &NewRun, limits: &RunLimits) -> io::Result<()> {
    validate_run_id(&new.run_id, limits)?;
    super::store::validate_station_id(&new.station)
}

/// A new Run's record: active, held by its Station from `now`, fenced at the
/// Headquarters `term` (at least 1).
pub(super) fn opened(new: NewRun, ttl: Duration, now: f64, term: u64) -> RunRecord {
    RunRecord {
        handle: new
            .mission_handle
            .map(|handle| run_handle(&handle, new.number)),
        id: new.run_id,
        mission_id: new.mission_id,
        operation: new.operation,
        provider_id: new.provider_id,
        station: new.station,
        theater: new.theater,
        number: new.number,
        predecessor: new.predecessor,
        status: RunStatus::Active,
        parked_until: None,
        lease_expires: now + ttl.as_secs_f64(),
        fence: term.max(1),
        exposure: new.exposure,
        launch: new.launch,
        recent: Vec::new(),
        checkpoint: None,
        checkpointed_at: None,
        lost: None,
        ended_by: None,
        last_activity_at: None,
        account: new.account,
        opened_at: Some(now),
        closed_at: None,
        result: None,
        window: new.window,
        verdict: None,
        deliverables: Vec::new(),
        derived: Vec::new(),
        claimed: Vec::new(),
        evidence: Vec::new(),
        probe_requested: None,
        comments_through: new.comments_through,
        compacted_to: new.compacted_to,
        recommendation: None,
        starts: new.start.into_iter().collect(),
        ran_on: new.ran_on,
        restrictions: new.restrictions,
        loadouts: new.loadouts,
        brief: new.brief,
        input: new.input,
    }
}

/// Gives `station` the lease on `record` until `now + ttl`. A lapsed lease of another
/// Station is taken over with a fence above both its own and the Headquarters `term`.
pub(super) fn take(
    record: &mut RunRecord,
    station: &str,
    ttl: Duration,
    now: f64,
    term: impl FnOnce() -> io::Result<u64>,
) -> Result<(), RunError> {
    if record.status.is_closed() {
        return Err(RunError::Ended);
    }
    if record.station != station {
        if record.leased_at(now) {
            return Err(RunError::HeldBy(record.station.clone()));
        }
        record.station = station.to_owned();
        record.fence = term()?.max(record.fence + 1);
        // What the earlier holder knew of how the harness ended is its own; the new holder
        // sees for itself.
        record.ended_by = None;
        record.last_activity_at = None;
    }
    record.lease_expires = now + ttl.as_secs_f64();
    Ok(())
}

/// Refuses a write of `station` to a Run whose brief is claimed again: `lease` is the brief's
/// claim now, when it has one. A brief with no claim (finished, or queued again) refuses nothing;
/// the next claim does.
pub(crate) fn check_brief(
    brief: Option<&BriefGeneration>,
    lease: Option<&super::store::Lease>,
    station: &str,
) -> Result<(), RunError> {
    let (Some(brief), Some(lease)) = (brief, lease) else {
        return Ok(());
    };
    if lease.number() == brief.generation && lease.station() == station {
        return Ok(());
    }
    Err(RunError::BriefMoved {
        key: brief.key.clone(),
        station: lease.station().to_owned(),
        generation: lease.number(),
        launched: brief.generation,
    })
}

/// Refuses what `station` files on a Run it was not the last to take, with `fence`.
pub(super) fn check_taken_by(
    run: Option<&RunRecord>,
    station: &str,
    fence: u64,
) -> Result<(), RunError> {
    let run = run.ok_or(RunError::NotFound)?;
    if run.station == station && run.fence == fence {
        Ok(())
    } else {
        Err(RunError::Stale)
    }
}

/// Applies `update` (and a renewal) to `record` if `station` holds it with `fence`. The write
/// binds a new brief claim when the update carries one; [`check_brief`] judges the result.
pub(super) fn apply_fenced(
    record: &mut RunRecord,
    station: &str,
    fence: u64,
    now: f64,
    renew: Option<Duration>,
    update: RunUpdate,
    limits: &RunLimits,
) -> Result<(), RunError> {
    if record.station != station || record.fence != fence {
        return Err(RunError::Stale);
    }
    if record.status.is_closed() {
        return Err(RunError::Ended);
    }
    if let Some(ttl) = renew {
        record.lease_expires = now + ttl.as_secs_f64();
    }
    if let Some(brief) = update.brief {
        record.brief = Some(brief);
    }
    if let Some(loadouts) = update.loadouts {
        record.loadouts = loadouts;
    }
    if let Some(provider) = update.provider_id {
        record.provider_id = Some(provider);
    }
    if let Some(launch) = update.launch {
        record.launch = Some(launch);
    }
    if let Some(account) = update.account {
        record.account = Some(account);
    }
    if let Some(recent) = update.recent {
        let skip = recent.len().saturating_sub(limits.recent_events.or_max());
        record.recent = recent
            .into_iter()
            .skip(skip)
            .map(|line| {
                line.chars()
                    .take(limits.recent_event_chars.or_max())
                    .collect()
            })
            .collect();
    }
    if let Some((checkpoint, at)) = update.checkpoint {
        record.checkpoint = Some(checkpoint);
        record.checkpointed_at = Some(at);
    }
    for exposure in update.exposure {
        if limits.exposures.allows(record.exposure.len() + 1)
            && !record
                .exposure
                .iter()
                .any(|known| known.source == exposure.source)
        {
            record.exposure.push(exposure);
        }
    }
    if let Some(deliverables) = update.deliverables {
        let skip = deliverables
            .len()
            .saturating_sub(limits.deliverables.or_max());
        record.deliverables = deliverables.into_iter().skip(skip).collect();
    }
    for (kept, given) in [
        (&mut record.derived, update.derived),
        (&mut record.claimed, update.claimed),
    ] {
        if let Some(list) = given {
            let skip = list.len().saturating_sub(limits.deliverables.or_max());
            *kept = list.into_iter().skip(skip).collect();
        }
    }
    if !update.evidence.is_empty() {
        let detail = limits.evidence_detail_chars.or_max();
        record
            .evidence
            .extend(update.evidence.into_iter().map(|mut found| {
                found.detail = found.detail.chars().take(detail).collect();
                found
            }));
        let skip = record
            .evidence
            .len()
            .saturating_sub(limits.evidence_entries.or_max());
        record.evidence.drain(..skip);
    }
    if let Some(mut start) = update.start {
        let excerpt = limits.prompt_excerpt_chars.or_max();
        start.prompt.excerpt = start.prompt.excerpt.chars().take(excerpt).collect();
        record.starts.push(start);
        let skip = record
            .starts
            .len()
            .saturating_sub(limits.start_entries.or_max());
        record.starts.drain(..skip);
    }
    if let Some(by) = update.ended_by {
        record.ended_by = Some(by);
        record.last_activity_at = update.last_activity_at;
    }
    if update.probed {
        record.probe_requested = None;
    }
    if let Some(result) = update.result {
        let cut = |text: String| {
            text.chars()
                .take(limits.recent_event_chars.or_max())
                .collect()
        };
        let state = match result.state {
            ResultState::Other(word) => ResultState::Other(cut(word)),
            known => known,
        };
        // The Registry dates the moment a Run came to report a state, not the holder.
        let since = record
            .result
            .as_ref()
            .filter(|held| held.state == state)
            .and_then(|held| held.since)
            .or(Some(now as u64));
        record.result = Some(RunResult {
            state,
            reason: result.reason.map(cut),
            denied_tools: result.denied_tools,
            changes: result.changes,
            since,
        });
    }
    if let Some(status) = update.status {
        if status.is_closed() {
            record.closed_at = Some(now);
        }
        record.status = status;
        record.parked_until = match status {
            RunStatus::Parked => update.parked_until.or(record.parked_until),
            _ => None,
        };
    }
    Ok(())
}

/// Marks `record` lost for `reason` once its lease lapsed, moving its fence past the
/// holder's and the Headquarters `term`.
pub(super) fn lose(
    record: &mut RunRecord,
    reason: &str,
    now: f64,
    term: impl FnOnce() -> io::Result<u64>,
    limits: &RunLimits,
) -> Result<(), RunError> {
    if record.status.is_closed() {
        return Err(RunError::Ended);
    }
    if record.leased_at(now) {
        return Err(RunError::HeldBy(record.station.clone()));
    }
    record.status = RunStatus::Lost;
    record.closed_at = Some(now);
    record.parked_until = None;
    // A Run lost with no end written by its holder lost its Station.
    record
        .ended_by
        .get_or_insert(RunEnd::new(RunEndKind::StationGone));
    record.lost = Some(
        reason
            .chars()
            .take(limits.recent_event_chars.or_max())
            .collect(),
    );
    record.fence = term()?.max(record.fence + 1);
    // The Run reports nothing more, and its Mission is queued for another run until the
    // Operation's `on_lost` files it failed.
    record.result = Some(RunResult {
        state: MissionState::Queued.into(),
        reason: Some(LOST_REASON.to_owned()),
        denied_tools: 0,
        changes: record.result.as_ref().and_then(|held| held.changes),
        since: Some(now as u64),
    });
    Ok(())
}

/// The reason a lost Run's result carries; the Run's `lost` field says why it was lost.
pub const LOST_REASON: &str = "lost";

/// Whether a Run result's state is one nothing more is reported in.
fn ends_result(state: &ResultState) -> bool {
    state.ends()
}

/// Gives each closed Run of a Mission that still reports a state which is not an end a result
/// of its own: `latest` for the highest run of `window`, `earlier` for those before it, and
/// nothing for a later window's. Answers the records changed.
pub(super) fn settle_results(
    records: Vec<RunRecord>,
    window: Option<&str>,
    latest: &RunResult,
    earlier: &RunResult,
    limits: &RunLimits,
) -> Vec<RunRecord> {
    let last = records
        .iter()
        .filter(|record| record.window.as_deref() == window)
        .map(|record| record.number)
        .max();
    let cut = |text: &str| -> String {
        text.chars()
            .take(limits.recent_event_chars.or_max())
            .collect()
    };
    records
        .into_iter()
        .filter(|record| {
            record.status.is_closed()
                && last.is_none_or(|last| record.number <= last)
                && record
                    .result
                    .as_ref()
                    .is_none_or(|result| !ends_result(&result.state))
        })
        .map(|mut record| {
            let result = if Some(record.number) == last {
                latest
            } else {
                earlier
            };
            record.result = Some(RunResult {
                state: match &result.state {
                    ResultState::Other(word) => ResultState::Other(cut(word)),
                    known => known.clone(),
                },
                reason: result.reason.as_deref().map(cut),
                denied_tools: record.result.as_ref().map_or(0, |held| held.denied_tools),
                changes: record.result.as_ref().and_then(|held| held.changes),
                since: None,
            });
            record
        })
        .collect()
}

/// Ends the earlier Runs of each Mission whose latest Run is closed in an end state while they
/// still report work (`working`, `verifying`, `queued`), as `abandoned`, so none of them is shown
/// as open work. A Mission waiting in the queue is not over and is left alone, as is one whose
/// latest Run `in_area` refuses. Each Mission is audited as `run.heal` under `actor` before its
/// records change. Answers the Runs changed.
#[cfg_attr(not(feature = "daemon"), allow(dead_code))]
pub(crate) fn heal_superseded(
    registry: &dyn RegistryBackend,
    records: &[RunRecord],
    queued: impl Fn(&str) -> bool,
    in_area: impl Fn(&RunRecord) -> bool,
    actor: &str,
    resource: &str,
    at: f64,
) -> usize {
    let mut latest: std::collections::BTreeMap<&str, &RunRecord> = Default::default();
    for record in records {
        match latest.get(record.mission_id.as_str()) {
            Some(held) if held.number >= record.number => {}
            _ => {
                latest.insert(record.mission_id.as_str(), record);
            }
        }
    }
    let stale: std::collections::BTreeSet<&str> = records
        .iter()
        .filter(|record| {
            latest
                .get(record.mission_id.as_str())
                .is_some_and(|last| record.number < last.number)
                && record.status.is_closed()
                && record
                    .result
                    .as_ref()
                    .is_none_or(|held| !ends_result(&held.state))
        })
        .map(|record| record.mission_id.as_str())
        .collect();
    let mut healed = 0;
    for (mission, last) in latest {
        let Some(result) = last
            .result
            .as_ref()
            .filter(|result| ends_result(&result.state) && last.status.is_closed())
        else {
            continue;
        };
        let stale = stale.contains(mission);
        if !stale || queued(mission) || !in_area(last) {
            continue;
        }
        let audit = AuditRecord {
            id: format!("run.heal-{}", uuid::Uuid::new_v4().simple()),
            actor: actor.to_owned(),
            action: "run.heal".to_owned(),
            operation: last.operation.clone().unwrap_or_default(),
            resource: Some(resource.to_owned()),
            target: mission.to_owned(),
            at,
        };
        if let Err(error) = registry.record_audit(&audit) {
            tracing::warn!(%error, "Mission {mission:?}: its Run records were not healed, since the audit record was not written");
            continue;
        }
        let earlier =
            RunResult::new(MissionState::Abandoned).reason(Some(RunResult::SUPERSEDED.to_owned()));
        match registry.settle_results(mission, last.window.as_deref(), result, &earlier) {
            Ok(changed) => healed += changed,
            Err(error) => {
                tracing::warn!(%error, "Mission {mission:?}: its Run records were not healed");
            }
        }
    }
    healed
}

/// Checks a verdict's bounds before it is stored.
pub(super) fn validate_verdict(verdict: &MissionVerdict, limits: &RunLimits) -> io::Result<()> {
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidInput, message);
    if verdict.by.trim().is_empty() || !verdict.at.is_finite() || verdict.at <= 0.0 {
        return Err(invalid(
            "a verdict needs the person who gave it and a positive time".to_owned(),
        ));
    }
    if verdict.note.as_deref().is_some_and(|note| {
        note.trim().is_empty()
            || !limits.verdict_note_bytes.allows(note.len())
            || note
                .chars()
                .any(|character| character.is_control() && !"\n\t".contains(character))
    }) {
        return Err(invalid(format!(
            "the note must be 1 to {} bytes without control characters other than newlines",
            limits.verdict_note_bytes
        )));
    }
    if let Some(amendment) = &verdict.amendment
        && (verdict.verdict != OutcomeVerdict::Redispatch
            || amendment.trim().is_empty()
            || !limits.amendment_bytes.allows(amendment.len())
            || amendment.chars().any(|character| {
                character.is_control()
                    && !"
	"
                    .contains(character)
            }))
    {
        return Err(invalid(format!(
            "an amendment goes only with a redispatch, within {} bytes and without control              characters other than newlines",
            limits.amendment_bytes
        )));
    }
    Ok(())
}

/// What a decision names as its Operation when the Mission has none.
pub const NO_OPERATION: &str = "";

/// Whether `by` is a charge: a decision of a charge is one decision, a person's replaces it.
fn is_charge(by: &str) -> bool {
    by.starts_with("charge:")
}

/// Puts `verdict` on the run that ended done or held. A person's verdict replaces any there; a
/// charge's replaces a person's never and another charge's never, so two charges that decide at
/// once give one decision: the first.
pub(super) fn apply_verdict(
    record: &mut RunRecord,
    verdict: MissionVerdict,
) -> Result<(), RunError> {
    record.takes_verdict()?;
    if let Some(held) = &record.verdict
        && is_charge(&verdict.by)
        && held.by != verdict.by
    {
        return Err(RunError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} has already decided this Mission", held.by),
        )));
    }
    record.verdict = Some(verdict);
    Ok(())
}

/// Puts `recommendation` on the run; only one being verified takes it.
pub(super) fn apply_recommendation(
    record: &mut RunRecord,
    recommendation: MissionVerdict,
) -> Result<(), RunError> {
    let state = record
        .result
        .as_ref()
        .map_or("unrecorded", |result| result.state.as_str());
    if state != "verifying" || record.status.is_closed() {
        return Err(RunError::Unsettled(state.to_owned()));
    }
    record.recommendation = Some(recommendation);
    Ok(())
}

/// Marks `record` as asked to be probed; only a run being verified takes the request.
pub(super) fn apply_probe_request(record: &mut RunRecord, at: f64) -> Result<(), RunError> {
    let state = record
        .result
        .as_ref()
        .map_or("unrecorded", |result| result.state.as_str());
    if state != "verifying" || record.status.is_closed() {
        return Err(RunError::Unsettled(state.to_owned()));
    }
    record.probe_requested = Some(at);
    Ok(())
}

/// Checks a final report's bounds before it is stored.
pub(super) fn validate_final_report(report: &FinalReport, limits: &RunLimits) -> io::Result<()> {
    validate_run_id(&report.run_id, limits)?;
    if !limits.final_report_bytes.allows(report.text.len()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "a final report is at most {} bytes",
                limits.final_report_bytes
            ),
        ));
    }
    Ok(())
}

/// Every exposure of `records` (one Mission's Runs, in ID order), earliest first, one
/// entry per source.
pub(super) fn merged_exposure(records: impl IntoIterator<Item = RunRecord>) -> Vec<Exposure> {
    let mut merged: Vec<Exposure> = Vec::new();
    for record in records {
        for exposure in record.exposure {
            match merged
                .iter_mut()
                .find(|known| known.source == exposure.source)
            {
                Some(known) => known.at = known.at.min(exposure.at),
                None => merged.push(exposure),
            }
        }
    }
    merged.sort_by(|left, right| left.at.total_cmp(&right.at));
    merged
}

/// What a person's word on a Mission's Run needs of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judging {
    /// A verdict: the Run ended done or held, or is being verified.
    Verdict,
    /// A recommendation, a probe or a decision: the Run is being verified.
    Verifying,
}

impl Judging {
    fn takes(self, record: &RunRecord) -> Result<(), RunError> {
        match self {
            Self::Verdict => record.takes_verdict(),
            Self::Verifying => {
                if holds_verification(record) {
                    Ok(())
                } else {
                    Err(RunError::Unsettled(state_of(record).to_owned()))
                }
            }
        }
    }
}

fn state_of(record: &RunRecord) -> &str {
    record
        .result
        .as_ref()
        .map_or("unrecorded", |result| result.state.as_str())
}

/// Whether `record` is open and waits for a verdict on its result.
pub(crate) fn holds_verification(record: &RunRecord) -> bool {
    state_of(record) == "verifying" && !record.status.is_closed()
}

/// The Run a person's verdict, recommendation or probe is on, among `records` (the Runs of one
/// Mission), judged by what the Registry holds now: the caller reads them and `lease` in the one
/// transaction (or under the one lock) that then writes the result.
///
/// With `named` (a Run's UID or handle) it is that Run, which must belong to `operation` and take
/// `judging`. Without it, it is the Mission's latest Run, except that a latest one which is lost
/// gives way to the Run that holds verification. Either way the Run's brief must still be claimed
/// by the Station that holds the Run, at the generation it was launched under.
///
/// # Errors
///
/// `NotFound` when `operation` has no Run at the Mission (and none is named); `WrongRun` naming
/// the Run that holds verification when `named` is not a Run to judge; `Unsettled` with the
/// state of the latest Run when it cannot take `judging`; `BriefMoved`; `Io` from `lease`.
pub fn judged_run(
    records: impl IntoIterator<Item = RunRecord>,
    operation: &str,
    named: Option<&str>,
    judging: Judging,
    lease: impl FnOnce(&str) -> io::Result<Option<super::store::Lease>>,
) -> Result<RunRecord, RunError> {
    let records: Vec<RunRecord> = records
        .into_iter()
        .filter(|record| record.operation.as_deref().unwrap_or(NO_OPERATION) == operation)
        .collect();
    let verifying = latest(records.iter().filter(|r| holds_verification(r)).cloned());
    let target = match named {
        Some(name) => {
            let wrong = || RunError::WrongRun {
                named: name.to_owned(),
                verifying: verifying.as_ref().map(|record| record.id.clone()),
            };
            let record = records
                .iter()
                .find(|record| record.id == name || record.handle.as_deref() == Some(name))
                .ok_or_else(wrong)?;
            judging.takes(record).map_err(|_| wrong())?;
            record.clone()
        }
        None => {
            let newest = latest(records.iter().cloned()).ok_or(RunError::NotFound)?;
            let target = match verifying {
                Some(holder) if newest.status == RunStatus::Lost => holder,
                _ => newest,
            };
            judging.takes(&target)?;
            target
        }
    };
    if let Some(brief) = &target.brief {
        check_brief(Some(brief), lease(&brief.key)?.as_ref(), &target.station)?;
    }
    Ok(target)
}

/// The highest run among `records`.
pub(super) fn latest(records: impl IntoIterator<Item = RunRecord>) -> Option<RunRecord> {
    records.into_iter().max_by(|left, right| {
        left.number
            .cmp(&right.number)
            .then(left.lease_expires.total_cmp(&right.lease_expires))
    })
}

/// Which Runs a read answers: every one that each condition given names. What is asked for is
/// what the store reads, so a caller that wants some of the Runs says so here.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunQuery {
    pub(super) operation: Option<String>,
    pub(super) missions: Option<std::collections::BTreeSet<String>>,
    pub(super) providers: Option<std::collections::BTreeSet<String>>,
    pub(super) since: Option<f64>,
    pub(super) open: bool,
    pub(super) unsettled: bool,
    pub(super) provided: bool,
    pub(super) latest: bool,
}

impl RunQuery {
    /// Every Run.
    pub fn new() -> Self {
        Self::default()
    }

    /// The Runs recorded under the Operation `id`.
    #[must_use]
    pub fn operation(mut self, id: impl Into<String>) -> Self {
        self.operation = Some(id.into());
        self
    }

    /// The Runs of the Missions with these UIDs; none for no UID.
    #[must_use]
    pub fn missions(mut self, uids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.missions = Some(uids.into_iter().map(Into::into).collect());
        self
    }

    /// The Run the provider names `id`.
    #[must_use]
    pub fn provider(self, id: impl Into<String>) -> Self {
        self.providers([id.into()])
    }

    /// The Runs their providers name with one of `ids`; none for no ID.
    #[must_use]
    pub fn providers(mut self, ids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.providers = Some(ids.into_iter().map(Into::into).collect());
        self
    }

    /// The Runs that closed at `at` (Unix seconds) or later, and those that have no closing
    /// time and opened then.
    #[must_use]
    pub fn since(mut self, at: f64) -> Self {
        self.since = Some(at);
        self
    }

    /// The Runs that are neither `Ended` nor `Lost`.
    #[must_use]
    pub fn open(mut self) -> Self {
        self.open = true;
        self
    }

    /// The Runs whose result is not one nothing more is reported in ([`ResultState::ends`]).
    #[must_use]
    pub fn unsettled(mut self) -> Self {
        self.unsettled = true;
        self
    }

    /// The Runs whose provider has given them an ID.
    #[must_use]
    pub fn provided(mut self) -> Self {
        self.provided = true;
        self
    }

    /// Of the Runs the other conditions name, each Mission's one of the greatest number.
    #[must_use]
    pub fn latest(mut self) -> Self {
        self.latest = true;
        self
    }

    /// Whether every condition but [`latest`](Self::latest), which takes the other Runs to
    /// tell, names `run`.
    fn names(&self, run: &RunRecord) -> bool {
        self.operation
            .as_deref()
            .is_none_or(|operation| run.operation.as_deref() == Some(operation))
            && self
                .missions
                .as_ref()
                .is_none_or(|missions| missions.contains(&run.mission_id))
            && self.providers.as_ref().is_none_or(|providers| {
                run.provider_id
                    .as_ref()
                    .is_some_and(|provider| providers.contains(provider))
            })
            && self.since.is_none_or(|since| {
                run.closed_at
                    .or(run.opened_at)
                    .is_some_and(|at| at >= since)
            })
            && (!self.open || !run.status.is_closed())
            && (!self.unsettled
                || run
                    .result
                    .as_ref()
                    .is_none_or(|result| !ends_result(&result.state)))
            && (!self.provided || run.provider_id.is_some())
    }

    /// Those of `runs` it names, in the order given.
    pub(super) fn of(&self, mut runs: Vec<RunRecord>) -> Vec<RunRecord> {
        runs.retain(|run| self.names(run));
        if self.latest {
            let mut newest = std::collections::HashMap::<String, u32>::new();
            for run in &runs {
                let number = newest.entry(run.mission_id.clone()).or_default();
                *number = run.number.max(*number);
            }
            runs.retain(|run| newest.get(&run.mission_id) == Some(&run.number));
        }
        runs
    }
}

/// Agent Run records with their fenced leases.
pub trait RunStore {
    /// The Runs `query` names, in the order of their UIDs.
    ///
    /// # Errors
    ///
    /// Returns an error when the Run records cannot be read.
    fn find_runs(&self, query: &RunQuery) -> io::Result<Vec<RunRecord>>;

    /// How many Runs each Mission that has one has, by the Mission's UID.
    ///
    /// # Errors
    ///
    /// Returns an error when the Run records cannot be read.
    fn run_counts(&self) -> io::Result<std::collections::BTreeMap<String, u64>>;

    /// Records a new Run held by its Station and returns it with its fencing token.
    ///
    /// # Errors
    ///
    /// `Exists` when the ID is taken or the Mission already has a record of that run; `Io`
    /// for an invalid ID, record or Registry failure.
    fn open_run(&self, new: NewRun, ttl: Duration) -> Result<RunRecord, RunError>;

    /// Reads one Run record.
    fn run(&self, id: &str) -> io::Result<Option<RunRecord>>;

    /// Every way any Run of a Mission was exposed, earliest first, one entry per source.
    ///
    /// A later run inherits this, so exposure cannot be shed by starting again.
    ///
    /// # Errors
    ///
    /// Returns an error when the Run records cannot be read.
    fn mission_exposure(&self, mission_id: &str) -> io::Result<Vec<Exposure>>;

    /// Lists every Run record in stable ID order.
    fn runs(&self) -> io::Result<Vec<RunRecord>>;

    /// Lists the Run records of one Mission in stable ID order: a request about one Mission does
    /// not read every Run (the SQL Registry reads the Mission's rows by its index).
    ///
    /// # Errors
    ///
    /// Returns an error when the Run records cannot be read.
    fn mission_runs(&self, mission_id: &str) -> io::Result<Vec<RunRecord>>;

    /// Takes the lease on a Run for `station`, or renews it when `station` already holds it.
    ///
    /// A different holder's live lease is respected. A lapsed one is taken over with a fencing
    /// token above the previous holder's, which makes that holder's writes stale.
    ///
    /// # Errors
    ///
    /// `NotFound`, `Ended`, `HeldBy` while another Station's lease is live, or `Io`.
    fn take_run(&self, id: &str, station: &str, ttl: Duration) -> Result<RunRecord, RunError>;

    /// Extends the lease `station` holds on a Run, if it still holds it with `fence`.
    ///
    /// # Errors
    ///
    /// `Stale` when another Station took the Run or `fence` is not the current token.
    fn renew_run(
        &self,
        id: &str,
        station: &str,
        fence: u64,
        ttl: Duration,
    ) -> Result<RunRecord, RunError>;

    /// Applies `update` to a Run if `station` still holds it with `fence`.
    ///
    /// # Errors
    ///
    /// `Stale` when another Station took the Run or `fence` is not the current token.
    fn update_run(
        &self,
        id: &str,
        station: &str,
        fence: u64,
        update: RunUpdate,
    ) -> Result<RunRecord, RunError>;

    /// Marks a Run whose holder stopped renewing its lease as lost, giving the reason.
    ///
    /// The fencing token moves on, so the holder's writes are refused if it comes back.
    ///
    /// # Errors
    ///
    /// `NotFound`, `Ended` for a closed Run, `HeldBy` while its lease is live, or `Io`.
    fn lose_run(&self, id: &str, reason: &str) -> Result<RunRecord, RunError>;

    /// Settles the results of a Mission's closed Runs that still report a state which is not an
    /// end (`working`, `verifying`, `queued`): the highest run of `window` is given `latest`, those
    /// before it `earlier`, and a later window's nothing. When no Run answered `window` every one
    /// is an earlier window's. `window` is what the Runs record
    /// ([`recorded_window`](super::store::recorded_window)): `None` but for a standing Sleeper's. A
    /// Run another Station holds is left alone, since it is not closed. Answers how many records
    /// changed.
    ///
    /// Call it when the Mission itself is ended or queued again, so that no Run of it reports
    /// work that is over.
    ///
    /// # Errors
    ///
    /// Returns an error when the Run records cannot be read or written.
    fn settle_results(
        &self,
        mission_id: &str,
        window: Option<&str>,
        latest: &RunResult,
        earlier: &RunResult,
    ) -> io::Result<usize>;

    /// The latest run at a Mission: the Run record with the highest run number.
    ///
    /// # Errors
    ///
    /// Returns an error when the Run records cannot be read.
    fn latest_run(&self, mission_id: &str) -> io::Result<Option<RunRecord>>;

    /// Records a person's verdict on the latest run at a Mission of `operation`, replacing any
    /// it has. It needs no lease: a person's word, not a holder's write.
    ///
    /// # Errors
    ///
    /// As [`RunStore::record_verdict_on`] with no Run named.
    fn record_verdict(
        &self,
        operation: &str,
        mission_id: &str,
        verdict: &MissionVerdict,
    ) -> Result<RunRecord, RunError> {
        self.record_verdict_on(operation, mission_id, None, verdict)
    }

    /// Records a person's verdict on the Run `run` (a UID or handle) of a Mission of
    /// `operation`, or on the one [`judged_run`] picks when none is named, replacing any it has.
    /// The Run is chosen and written in one step, so a Run that stopped being the one to judge
    /// is refused, never replaced by another. It needs no lease: a person's word, not a
    /// holder's write.
    ///
    /// # Errors
    ///
    /// As [`judged_run`], and `Io` for a verdict out of bounds or a Registry failure.
    fn record_verdict_on(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        verdict: &MissionVerdict,
    ) -> Result<RunRecord, RunError>;

    /// Records what a charge held at `desk` clearance advises for the latest run at a Mission
    /// of `operation`, replacing any it has. It settles nothing and needs no lease.
    ///
    /// # Errors
    ///
    /// As [`RunStore::record_recommendation_on`] with no Run named.
    fn record_recommendation(
        &self,
        operation: &str,
        mission_id: &str,
        recommendation: &MissionVerdict,
    ) -> Result<RunRecord, RunError> {
        self.record_recommendation_on(operation, mission_id, None, recommendation)
    }

    /// As [`RunStore::record_verdict_on`] for what a charge advises of a Run being verified.
    ///
    /// # Errors
    ///
    /// As [`judged_run`], and `Io` for a recommendation out of bounds or a Registry failure.
    fn record_recommendation_on(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        recommendation: &MissionVerdict,
    ) -> Result<RunRecord, RunError>;

    /// Asks for the latest run at a Mission of `operation` to have its deliverables probed;
    /// the Station that holds it does so on its next pass and clears the request. It needs no
    /// lease: a person's word, not a holder's write.
    ///
    /// # Errors
    ///
    /// As [`RunStore::request_probe_on`] with no Run named.
    fn request_probe(
        &self,
        operation: &str,
        mission_id: &str,
        at: f64,
    ) -> Result<RunRecord, RunError> {
        self.request_probe_on(operation, mission_id, None, at)
    }

    /// As [`RunStore::record_verdict_on`] for a request to probe a Run being verified.
    ///
    /// # Errors
    ///
    /// As [`judged_run`], and `Io` for a Registry failure.
    fn request_probe_on(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        at: f64,
    ) -> Result<RunRecord, RunError>;

    /// Keeps a Run's final report, replacing the one it has, when `station` is the last to have
    /// taken the Run, with `fence`. A lease that lapsed and nobody took is no bar: the message is
    /// the Run's all the same.
    ///
    /// # Errors
    ///
    /// [`RunError::NotFound`] for no such Run, [`RunError::Stale`] when another Station took it or
    /// it was taken again since, `InvalidInput` for an invalid Run ID or a report over its limit;
    /// I/O errors otherwise.
    fn file_final_report(
        &self,
        report: &FinalReport,
        station: &str,
        fence: u64,
    ) -> Result<(), RunError>;

    /// A Run's final report, if it filed one.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an invalid Run ID; I/O errors otherwise.
    fn final_report(&self, run_id: &str) -> io::Result<Option<FinalReport>>;
}

impl RunStore for FileRegistry {
    fn find_runs(&self, query: &RunQuery) -> io::Result<Vec<RunRecord>> {
        Ok(query.of(self.runs()?))
    }

    fn run_counts(&self) -> io::Result<std::collections::BTreeMap<String, u64>> {
        let mut counts = std::collections::BTreeMap::new();
        for run in self.runs()? {
            *counts.entry(run.mission_id).or_default() += 1;
        }
        Ok(counts)
    }

    fn open_run(&self, new: NewRun, ttl: Duration) -> Result<RunRecord, RunError> {
        self.open_run_at(new, ttl, unix_time()?)
    }

    fn run(&self, id: &str) -> io::Result<Option<RunRecord>> {
        validate_run_id(id, &self.current_limits().runs)?;
        let _lock = self.lock()?;
        read_run(&self.run_path(id), &self.current_limits().runs)
    }

    fn mission_exposure(&self, mission_id: &str) -> io::Result<Vec<Exposure>> {
        Ok(merged_exposure(
            self.runs()?
                .into_iter()
                .filter(|record| record.mission_id == mission_id),
        ))
    }

    fn runs(&self) -> io::Result<Vec<RunRecord>> {
        let _lock = self.lock()?;
        self.runs_locked()
    }

    fn mission_runs(&self, mission_id: &str) -> io::Result<Vec<RunRecord>> {
        Ok(self
            .runs()?
            .into_iter()
            .filter(|record| record.mission_id == mission_id)
            .collect())
    }

    fn take_run(&self, id: &str, station: &str, ttl: Duration) -> Result<RunRecord, RunError> {
        self.take_run_at(id, station, ttl, unix_time()?)
    }

    fn renew_run(
        &self,
        id: &str,
        station: &str,
        fence: u64,
        ttl: Duration,
    ) -> Result<RunRecord, RunError> {
        self.write_fenced(
            id,
            station,
            fence,
            unix_time()?,
            Some(ttl),
            RunUpdate::default(),
        )
    }

    fn update_run(
        &self,
        id: &str,
        station: &str,
        fence: u64,
        update: RunUpdate,
    ) -> Result<RunRecord, RunError> {
        self.write_fenced(id, station, fence, unix_time()?, None, update)
    }

    fn lose_run(&self, id: &str, reason: &str) -> Result<RunRecord, RunError> {
        self.lose_run_at(id, reason, unix_time()?)
    }

    fn settle_results(
        &self,
        mission_id: &str,
        window: Option<&str>,
        latest: &RunResult,
        earlier: &RunResult,
    ) -> io::Result<usize> {
        let _lock = self.lock()?;
        let records = self
            .runs_locked()?
            .into_iter()
            .filter(|record| record.mission_id == mission_id)
            .collect();
        let changed = settle_results(
            records,
            window,
            latest,
            earlier,
            &self.current_limits().runs,
        );
        for record in &changed {
            self.write_run(&self.run_path(&record.id), record)?;
        }
        Ok(changed.len())
    }

    fn latest_run(&self, mission_id: &str) -> io::Result<Option<RunRecord>> {
        Ok(latest(
            self.runs()?
                .into_iter()
                .filter(|record| record.mission_id == mission_id),
        ))
    }

    fn record_verdict_on(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        verdict: &MissionVerdict,
    ) -> Result<RunRecord, RunError> {
        validate_verdict(verdict, &self.current_limits().runs)?;
        let _lock = self.lock()?;
        let mut record = self.judged_locked(operation, mission_id, run, Judging::Verdict)?;
        apply_verdict(&mut record, verdict.clone())?;
        self.write_run(&self.run_path(&record.id), &record)?;
        Ok(record)
    }

    fn record_recommendation_on(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        recommendation: &MissionVerdict,
    ) -> Result<RunRecord, RunError> {
        validate_verdict(recommendation, &self.current_limits().runs)?;
        let _lock = self.lock()?;
        let mut record = self.judged_locked(operation, mission_id, run, Judging::Verifying)?;
        apply_recommendation(&mut record, recommendation.clone())?;
        self.write_run(&self.run_path(&record.id), &record)?;
        Ok(record)
    }

    fn request_probe_on(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        at: f64,
    ) -> Result<RunRecord, RunError> {
        let _lock = self.lock()?;
        let mut record = self.judged_locked(operation, mission_id, run, Judging::Verifying)?;
        apply_probe_request(&mut record, at)?;
        self.write_run(&self.run_path(&record.id), &record)?;
        Ok(record)
    }

    fn file_final_report(
        &self,
        report: &FinalReport,
        station: &str,
        fence: u64,
    ) -> Result<(), RunError> {
        let limits = &self.current_limits().runs;
        validate_final_report(report, limits)?;
        let bytes = serde_json::to_vec(report).map_err(io::Error::other)?;
        let _lock = self.lock()?;
        let run = read_run(&self.run_path(&report.run_id), limits)?;
        check_taken_by(run.as_ref(), station, fence)?;
        Ok(self.write_atomic(&self.final_report_path(&report.run_id), &bytes)?)
    }

    fn final_report(&self, run_id: &str) -> io::Result<Option<FinalReport>> {
        validate_run_id(run_id, &self.current_limits().runs)?;
        let _lock = self.lock()?;
        match fs::read(self.final_report_path(run_id)) {
            Ok(bytes) => newer::read(Kind::FinalReport, run_id, &bytes)
                .map(Some)
                .map_err(|error| invalid_data(format!("invalid final report: {error}"))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl FileRegistry {
    /// The Run a person's word on a Mission is on, read under the lock the caller holds.
    fn judged_locked(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        judging: Judging,
    ) -> Result<RunRecord, RunError> {
        let records = self
            .runs_locked()?
            .into_iter()
            .filter(|record| record.mission_id == mission_id);
        judged_run(records, operation, run, judging, |key| {
            BriefStore::lease(self, key)
        })
    }

    fn final_report_path(&self, id: &str) -> std::path::PathBuf {
        self.root.join("final-reports").join(format!("{id}.json"))
    }

    /// Removes the Run record `id` and its final report, under the lock the caller holds.
    /// Returns whether each was there.
    pub(super) fn purge_run_locked(&self, id: &str) -> io::Result<(bool, bool)> {
        let report = super::store::remove_existing(&self.final_report_path(id))?;
        let record = super::store::remove_existing(&self.run_path(id))?;
        Ok((record, report))
    }

    /// Every Run record, in ID order, under the lock the caller holds.
    pub(super) fn runs_locked(&self) -> io::Result<Vec<RunRecord>> {
        let mut records = Vec::new();
        let entries = match fs::read_dir(self.root.join("runs")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(records),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
                && let Some(record) = read_run(&path, &self.current_limits().runs)?
            {
                records.push(record);
            }
        }
        records.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(records)
    }
}

pub(super) fn read_run(
    path: &std::path::Path,
    limits: &RunLimits,
) -> io::Result<Option<RunRecord>> {
    match fs::read(path) {
        Ok(bytes) => parse_run(&bytes, limits).map(Some).map_err(|error| {
            name_unreadable(error, path.file_stem().and_then(|stem| stem.to_str()))
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Puts the record's key in a read error that says which family and where it failed.
fn name_unreadable(error: io::Error, key: Option<&str>) -> io::Error {
    let Some(mut passed) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<crate::wire::controls::PassedOver>())
        .cloned()
    else {
        return error;
    };
    passed.key = key.map(str::to_owned);
    io::Error::new(error.kind(), passed)
}

/// Reads a stored Run record, refusing one out of bounds.
pub(super) fn parse_run(bytes: &[u8], limits: &RunLimits) -> io::Result<RunRecord> {
    if !limits.record_bytes.allows(bytes.len()) {
        return Err(invalid_data("Run record exceeds the size limit"));
    }
    let record: RunRecord = serde_json::from_slice(bytes).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            crate::wire::controls::PassedOver {
                family: "Run record".to_owned(),
                key: None,
                position: Some(decode_position(&error)),
            },
        )
    })?;
    if !record.lease_expires.is_finite() || record.number == 0 {
        return Err(invalid_data("invalid Run record"));
    }
    Ok(record)
}

/// Where a stored record fails to decode: its line and column and, when the failure is the
/// record's shape, the field it names (an old or unknown name), which is never a value.
fn decode_position(error: &serde_json::Error) -> String {
    let at = format!("line {} column {}", error.line(), error.column());
    let text = error.to_string();
    for fault in ["unknown field `", "missing field `", "duplicate field `"] {
        let named = text
            .strip_prefix(fault)
            .and_then(|rest| rest.split('`').next())
            .filter(|name| {
                name.len() <= 64
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            });
        if let Some(name) = named {
            return format!("{fault}{name}` at {at}");
        }
    }
    at
}

/// The stored form of a Run record, within the size limit.
pub(super) fn run_json(record: &RunRecord, limits: &RunLimits) -> io::Result<Vec<u8>> {
    let bytes = serde_json::to_vec(record).map_err(io::Error::other)?;
    if !limits.record_bytes.allows(bytes.len()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Run record exceeds the size limit",
        ));
    }
    Ok(bytes)
}

impl FileRegistry {
    pub(super) fn write_run(&self, path: &std::path::Path, record: &RunRecord) -> io::Result<()> {
        self.write_atomic(path, &run_json(record, &self.current_limits().runs)?)
    }
}

/// A fresh record of run `number` of `mission`, for tests of what reads Run records.
#[cfg(test)]
pub(crate) fn opened_for_test(mission: &str, number: u32) -> RunRecord {
    opened(
        NewRun::builder(format!("{mission}.{number}"), mission, "s-1")
            .number(number, None)
            .build(),
        Duration::from_secs(60),
        0.0,
        1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::brief_data::LeaseMeta;
    use crate::directorates::registry::store::DEFAULT_LEASE;
    use crate::directorates::registry::suite::{Store, TestRegistry, backend_tests, brief, lapse};
    use std::sync::Arc;

    #[test]
    fn an_end_is_read_from_what_the_provider_reported() {
        assert_eq!(
            RunEnd::from_reason(
                "Claude Code exited with code 3 before completing",
                RunEndKind::Unknown
            ),
            RunEnd::exit_code(3)
        );
        assert_eq!(
            RunEnd::from_reason(
                "Claude Code was ended by signal 15 before completing the Run",
                RunEndKind::Unknown
            ),
            RunEnd::signal(15)
        );
        assert_eq!(
            RunEnd::from_reason("the agent closed its connection", RunEndKind::Unknown).by,
            RunEndKind::StreamClosed
        );
        assert_eq!(
            RunEnd::from_reason("its claim had no live Run behind it", RunEndKind::Unknown),
            RunEnd::new(RunEndKind::Unknown)
        );
        assert_eq!(RunEnd::exit_code(3).to_string(), "exit-code 3");
        assert_eq!(RunEnd::signal(9).to_string(), "signal 9");
    }

    backend_tests!(
        two_stations_sharing_a_registry_see_the_same_record,
        a_later_run_links_to_its_predecessor,
        a_stale_fencing_token_is_refused,
        a_run_write_under_an_old_brief_generation_is_refused,
        a_live_lease_cannot_be_taken_but_the_holder_renews_it,
        the_fencing_token_follows_the_headquarters_term_and_only_grows,
        status_changes_are_fenced_and_an_ended_run_is_closed,
        a_run_keeps_its_agent_times_and_the_result_of_its_last_write,
        a_result_is_dated_from_when_the_run_first_reported_its_state,
        only_a_lapsed_run_is_lost_and_its_holder_is_fenced_out,
        a_lost_run_reports_its_mission_queued_not_working,
        a_lost_run_keeps_how_it_ended_and_when_it_was_last_active,
        a_run_lost_with_no_end_written_lost_its_station,
        a_station_that_takes_a_run_over_does_not_inherit_the_end_its_holder_wrote,
        settling_results_ends_every_closed_run_still_reporting_work,
        healing_ends_the_earlier_runs_of_a_mission_whose_latest_run_ended,
        the_holder_records_launch_recent_events_and_checkpoints_within_bounds,
        the_latest_run_is_the_highest_run,
        unsafe_ids_are_rejected_before_touching_the_filesystem,
        a_verdict_lands_on_the_latest_run_that_ended,
        a_verdict_is_refused_on_an_run_with_no_outcome,
        a_verdict_names_the_run_it_judges_behind_a_newer_lost_attempt,
        two_charges_that_decide_one_verifying_run_give_one_decision,
        a_mission_with_no_operation_is_decided_under_no_operation,
        what_a_run_derived_and_its_report_claimed_is_kept_apart_from_what_was_declared,
        a_probe_and_a_recommendation_name_the_run_they_judge,
        a_word_on_a_run_whose_brief_moved_is_refused,
        an_outcome_is_filed_only_for_a_run_of_the_window_the_brief_is_queued_for,
        the_outcome_of_a_sleepers_run_is_filed_though_only_a_standing_ones_names_its_window,
        a_lost_window_is_refiled_only_by_a_run_of_its_own,
        a_windows_results_leave_a_later_windows_run_alone,
        a_final_report_is_kept_by_its_run_and_cut_when_long,
        a_station_whose_run_was_taken_over_does_not_replace_its_report,
        every_start_is_recorded_with_its_prompt_and_kept_within_bounds,
    );

    const NOW: f64 = 1_800_000_000.0;
    const TTL: Duration = Duration::from_secs(60);

    fn new_run() -> NewRun {
        NewRun::builder("s-1", "mission-1", "station-a")
            .theater("local")
            .build()
    }

    fn two_stations_sharing_a_registry_see_the_same_record(store: &dyn Store) {
        let first = store.handle();
        let second = store.handle();
        let opened = first
            .open_run_at(
                new_run().into_builder().provider_id("provider-1").build(),
                TTL,
                NOW,
            )
            .unwrap();

        let seen = second.run("s-1").unwrap().unwrap();
        assert_eq!(seen, opened);
        assert_eq!(seen.station, "station-a");
        assert_eq!(seen.theater.as_deref(), Some("local"));
        assert_eq!(seen.provider_id.as_deref(), Some("provider-1"));
        assert_eq!(seen.number, 1);
        assert_eq!(second.runs().unwrap(), vec![seen]);
        assert!(matches!(
            second.open_run_at(new_run(), TTL, NOW),
            Err(RunError::Exists)
        ));
    }

    fn a_later_run_links_to_its_predecessor(store: &dyn Store) {
        let registry = store.handle();
        registry.open_run_at(new_run(), TTL, NOW).unwrap();
        let next = registry
            .open_run_at(
                NewRun::builder("s-2", "mission-1", "station-a")
                    .number(2, Some("s-1".to_owned()))
                    .build(),
                TTL,
                NOW,
            )
            .unwrap();
        assert_eq!((next.number, next.predecessor.as_deref()), (2, Some("s-1")));
    }

    fn a_run_write_under_an_old_brief_generation_is_refused(store: &dyn Store) {
        let registry = store.handle();
        registry.submit_brief(&brief("fence")).unwrap();
        let first = registry
            .claim_with_lease(None, "station-a", TTL, LeaseMeta::default())
            .unwrap()
            .unwrap();
        let opened = registry
            .open_run_at(
                new_run()
                    .into_builder()
                    .brief(BriefGeneration::of(&first))
                    .build(),
                TTL,
                NOW,
            )
            .unwrap();
        assert_eq!(opened.brief, Some(BriefGeneration::new(first.key(), 1)));
        // While the claim stands, the holder writes and renews.
        registry
            .renew_run("s-1", "station-a", opened.fence, TTL)
            .unwrap();

        let lapsed = lapse(registry.as_ref(), first.key(), "station-a");
        registry.recover(&lapsed, 3, "station-b").unwrap();
        let second = registry
            .claim_with_lease(None, "station-b", TTL, LeaseMeta::default())
            .unwrap()
            .unwrap();
        assert_eq!(second.number(), 2);

        // The Run's own lease and fence are intact, and every write is refused all the same.
        let moved = |result: Result<RunRecord, RunError>| match result {
            Err(RunError::BriefMoved {
                station,
                generation,
                launched,
                ..
            }) => (station, generation, launched),
            other => panic!("expected the brief to have moved: {other:?}"),
        };
        let expected = ("station-b".to_owned(), 2, 1);
        assert_eq!(
            moved(registry.renew_run("s-1", "station-a", opened.fence, TTL)),
            expected
        );
        assert_eq!(
            moved(registry.update_run(
                "s-1",
                "station-a",
                opened.fence,
                RunUpdate::default().provider_id("late-write"),
            )),
            expected
        );
        // A Run launched now under the old generation is refused as well.
        assert_eq!(
            moved(
                registry.open_run_at(
                    NewRun::builder("s-2", "mission-1", "station-a")
                        .number(2, Some("s-1".to_owned()))
                        .brief(BriefGeneration::of(&first))
                        .build(),
                    TTL,
                    NOW,
                )
            ),
            expected
        );

        // Nothing of the refused writes reached the record, and it is not closed or lost.
        let kept = registry.run("s-1").unwrap().unwrap();
        assert_eq!(kept.provider_id, None);
        assert!(!kept.status.is_closed(), "{kept:?}");
        assert_eq!(kept.fence, opened.fence);

        // The claim's holder runs under the new generation.
        registry
            .open_run_at(
                NewRun::builder("s-3", "mission-1", "station-b")
                    .number(2, Some("s-1".to_owned()))
                    .brief(BriefGeneration::of(&second))
                    .build(),
                TTL,
                NOW,
            )
            .unwrap();
    }

    fn a_stale_fencing_token_is_refused(store: &dyn Store) {
        let registry = store.handle();
        let first = registry.open_run_at(new_run(), TTL, NOW).unwrap();

        // The first holder stops renewing; the second takes the lapsed lease.
        let later = NOW + 120.0;
        let taken = registry
            .take_run_at("s-1", "station-b", TTL, later)
            .unwrap();
        assert_eq!(taken.station, "station-b");
        assert!(taken.fence > first.fence);

        // Its old token, and even the right Station name with the old token, are refused.
        let update = RunUpdate::default().provider_id("late-write");
        for (station, fence) in [("station-a", first.fence), ("station-b", first.fence)] {
            assert!(matches!(
                registry.write_fenced("s-1", station, fence, later, None, update.clone()),
                Err(RunError::Stale)
            ));
        }
        assert!(matches!(
            registry.write_fenced("s-1", "station-a", taken.fence, later, None, update.clone()),
            Err(RunError::Stale)
        ));
        let record = registry.run("s-1").unwrap().unwrap();
        assert_eq!(record.provider_id, None);

        // The current holder's token still works.
        let written = registry
            .write_fenced("s-1", "station-b", taken.fence, later, None, update)
            .unwrap();
        assert_eq!(written.provider_id.as_deref(), Some("late-write"));
    }

    fn a_live_lease_cannot_be_taken_but_the_holder_renews_it(store: &dyn Store) {
        let registry = store.handle();
        let opened = registry.open_run_at(new_run(), TTL, NOW).unwrap();
        assert!(matches!(
            registry.take_run_at("s-1", "station-b", TTL, NOW + 30.0),
            Err(RunError::HeldBy(holder)) if holder == "station-a"
        ));
        let renewed = registry
            .take_run_at("s-1", "station-a", TTL, NOW + 30.0)
            .unwrap();
        assert_eq!(renewed.fence, opened.fence);
        assert!(renewed.lease_expires > opened.lease_expires);
        assert!(matches!(
            registry.take_run_at("s-1", "station-b", TTL, NOW + 80.0),
            Err(RunError::HeldBy(_))
        ));
        assert!(
            registry
                .take_run_at("s-1", "station-b", TTL, NOW + 200.0)
                .is_ok()
        );
    }

    fn the_fencing_token_follows_the_headquarters_term_and_only_grows(store: &dyn Store) {
        let registry = store.handle();
        registry.elect("hq-a", DEFAULT_LEASE).unwrap();
        let first = registry.open_run_at(new_run(), TTL, NOW).unwrap();
        assert_eq!(
            first.fence,
            registry.headquarters().unwrap().unwrap().term()
        );

        // A takeover inside the same election term still gets a larger token.
        let taken = registry
            .take_run_at("s-1", "station-b", TTL, NOW + 500.0)
            .unwrap();
        assert!(taken.fence > first.fence);
        let again = registry
            .take_run_at("s-1", "station-c", TTL, NOW + 1_000.0)
            .unwrap();
        assert!(again.fence > taken.fence);
    }

    /// A Mission of Operation `G` whose run `run` stands in `state`.
    fn run_in(store: &dyn Store, mission: &str, attempt: u32, state: &str) -> RunRecord {
        let registry = store.handle();
        let new = NewRun::builder(format!("{mission}-{attempt}"), mission, "station-a")
            .operation("G")
            .number(attempt, None)
            .build();
        let opened = registry.open_run_at(new, TTL, NOW).unwrap();
        registry
            .write_fenced(
                &opened.id,
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default().result(RunResult::new(state)),
            )
            .unwrap()
    }

    fn a_verdict_lands_on_the_latest_run_that_ended(store: &dyn Store) {
        let registry = store.handle();
        run_in(store, "m-1", 1, "failed");
        let last = run_in(store, "m-1", 2, "done");
        let verdict = MissionVerdict::new(
            OutcomeVerdict::Disputed,
            "person-1",
            NOW,
            Some("the tag was never pushed".to_owned()),
        );
        let judged = registry.record_verdict("G", "m-1", &verdict).unwrap();
        assert_eq!(judged.id, last.id);
        assert_eq!(judged.verdict.as_ref(), Some(&verdict));
        assert_eq!(
            registry.run(&last.id).unwrap().unwrap().verdict,
            Some(verdict)
        );
        assert_eq!(registry.run("m-1-1").unwrap().unwrap().verdict, None);

        // A person changes their mind: the latest verdict stands.
        let confirmed = MissionVerdict::new(OutcomeVerdict::Confirmed, "person-2", NOW + 1.0, None);
        let judged = registry.record_verdict("G", "m-1", &confirmed).unwrap();
        assert_eq!(judged.verdict, Some(confirmed));
        assert_eq!(
            judged.result.unwrap().state,
            MissionState::Done,
            "its state stays"
        );

        let held = run_in(store, "m-2", 1, "held");
        let judged = registry
            .record_verdict(
                "G",
                "m-2",
                &MissionVerdict::new(OutcomeVerdict::FailedVerification, "p", NOW, None),
            )
            .unwrap();
        assert_eq!(judged.id, held.id);
    }

    fn a_verdict_is_refused_on_an_run_with_no_outcome(store: &dyn Store) {
        let registry = store.handle();
        let verdict = MissionVerdict::new(OutcomeVerdict::Disputed, "p", NOW, None);
        assert!(matches!(
            registry.record_verdict("G", "m-none", &verdict),
            Err(RunError::NotFound)
        ));
        run_in(store, "m-1", 1, "done");
        assert!(
            matches!(
                registry.record_verdict("other", "m-1", &verdict),
                Err(RunError::NotFound)
            ),
            "another Operation's Mission is not found"
        );
        for state in ["working", "blocked", "failed", "abandoned"] {
            let mission = format!("m-{state}");
            run_in(store, &mission, 1, state);
            match registry.record_verdict("G", &mission, &verdict) {
                Err(RunError::Unsettled(found)) => assert_eq!(found, state),
                other => panic!("{state}: {other:?}"),
            }
        }
        // A later run that has not ended stands in the way of the earlier one's outcome.
        run_in(store, "m-retried", 1, "done");
        run_in(store, "m-retried", 2, "working");
        assert!(matches!(
            registry.record_verdict("G", "m-retried", &verdict),
            Err(RunError::Unsettled(_))
        ));
        for bad in [
            MissionVerdict::new(OutcomeVerdict::Disputed, " ", NOW, None),
            MissionVerdict::new(OutcomeVerdict::Disputed, "p", 0.0, None),
            MissionVerdict::new(OutcomeVerdict::Disputed, "p", NOW, Some(" ".to_owned())),
            MissionVerdict::new(
                OutcomeVerdict::Disputed,
                "p",
                NOW,
                Some("a\u{7}b".to_owned()),
            ),
            MissionVerdict::new(
                OutcomeVerdict::Disputed,
                "p",
                NOW,
                Some("x".repeat(RunLimits::default().verdict_note_bytes.or_max() + 1)),
            ),
        ] {
            assert!(
                matches!(
                    registry.record_verdict("G", "m-1", &bad),
                    Err(RunError::Io(error)) if error.kind() == io::ErrorKind::InvalidInput
                ),
                "{bad:?}"
            );
        }
    }

    /// Mission `m-1` of Operation `G`: run 1 is `verifying`, run 2 was lost after it.
    fn verifying_behind_a_lost_attempt(store: &dyn Store) -> Arc<dyn TestRegistry> {
        let registry = store.handle();
        run_in(store, "m-1", 1, "verifying");
        run_in(store, "m-1", 2, "working");
        registry
            .lose_run_at("m-1-2", "Station station-a went dark", NOW + 120.0)
            .unwrap();
        registry
    }

    fn two_charges_that_decide_one_verifying_run_give_one_decision(store: &dyn Store) {
        let registry = store.handle();
        run_in(store, "m-1", 1, "verifying");
        let said =
            |by: &str, verdict| MissionVerdict::new(verdict, by, NOW, Some("why".to_owned()));
        registry
            .record_verdict(
                "G",
                "m-1",
                &said("charge:operation:G", OutcomeVerdict::Redispatch),
            )
            .unwrap();
        // The other charge's decision is refused, whatever it says; the first stands.
        let refused =
            registry.record_verdict("G", "m-1", &said("charge:m", OutcomeVerdict::Confirmed));
        assert!(
            matches!(&refused, Err(RunError::Io(error)) if error.kind() == io::ErrorKind::AlreadyExists),
            "{refused:?}"
        );
        // The same charge may change its mind, and a person's word replaces any charge's.
        registry
            .record_verdict(
                "G",
                "m-1",
                &said("charge:operation:G", OutcomeVerdict::Confirmed),
            )
            .unwrap();
        let judged = registry
            .record_verdict("G", "m-1", &said("person-1", OutcomeVerdict::Disputed))
            .unwrap();
        assert_eq!(judged.verdict.unwrap().by, "person-1");
    }

    fn a_mission_with_no_operation_is_decided_under_no_operation(store: &dyn Store) {
        let registry = store.handle();
        let new = NewRun::builder("free-1", "free", "station-a").build();
        let opened = registry.open_run_at(new, TTL, NOW).unwrap();
        registry
            .write_fenced(
                &opened.id,
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default().result(RunResult::new(MissionState::Verifying)),
            )
            .unwrap();
        let verdict = MissionVerdict::new(OutcomeVerdict::Confirmed, "charge:m", NOW, None);
        // A named Operation does not own it.
        assert!(registry.record_verdict("G", "free", &verdict).is_err());
        let judged = registry
            .record_verdict(NO_OPERATION, "free", &verdict)
            .unwrap();
        assert_eq!(judged.verdict.unwrap().by, "charge:m");
    }

    fn what_a_run_derived_and_its_report_claimed_is_kept_apart_from_what_was_declared(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        let opened = run_in(store, "m-1", 1, "verifying");
        let parse = |text: &str| Deliverable::parse(text).unwrap();
        registry
            .write_fenced(
                &opened.id,
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default()
                    .deliverables(vec![parse("file:a.txt")])
                    .derived(vec![parse("branch"), parse("comment")])
                    .claimed(vec![parse("branch:feature-x")]),
            )
            .unwrap();
        let kept = registry.run(&opened.id).unwrap().unwrap();
        let words = |list: &[Deliverable]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(words(&kept.deliverables), ["file:a.txt"]);
        assert_eq!(words(&kept.derived), ["branch", "comment"]);
        assert_eq!(words(&kept.claimed), ["branch:feature-x"]);
    }

    fn a_verdict_names_the_run_it_judges_behind_a_newer_lost_attempt(store: &dyn Store) {
        let registry = verifying_behind_a_lost_attempt(store);
        let verdict = MissionVerdict::new(OutcomeVerdict::Disputed, "person-1", NOW, None);

        // Naming the lost newer attempt is refused, naming the Run that holds verification.
        match registry.record_verdict_on("G", "m-1", Some("m-1-2"), &verdict) {
            Err(RunError::WrongRun { named, verifying }) => {
                assert_eq!(
                    (named.as_str(), verifying.as_deref()),
                    ("m-1-2", Some("m-1-1"))
                );
            }
            other => panic!("{other:?}"),
        }
        // So is a Run of another Mission, of another Operation or none at all.
        run_in(store, "m-other", 1, "verifying");
        for named in ["m-other-1", "m-1-9"] {
            assert!(
                matches!(
                    registry.record_verdict_on("G", "m-1", Some(named), &verdict),
                    Err(RunError::WrongRun { .. })
                ),
                "{named}"
            );
        }
        assert!(matches!(
            registry.record_verdict_on("other", "m-1", Some("m-1-1"), &verdict),
            Err(RunError::WrongRun { .. } | RunError::NotFound)
        ));
        for id in ["m-1-1", "m-1-2", "m-other-1"] {
            assert_eq!(registry.run(id).unwrap().unwrap().verdict, None, "{id}");
        }

        // Unnamed, the lost latest gives way to the Run that holds verification.
        let judged = registry.record_verdict("G", "m-1", &verdict).unwrap();
        assert_eq!(judged.id, "m-1-1");
        assert_eq!(registry.run("m-1-2").unwrap().unwrap().verdict, None);

        // Named, by UID or by handle, it is that Run alone.
        let confirmed = MissionVerdict::new(OutcomeVerdict::Confirmed, "person-2", NOW + 1.0, None);
        let handle = registry.run("m-1-1").unwrap().unwrap().handle;
        let named = handle.as_deref().unwrap_or("m-1-1");
        let judged = registry
            .record_verdict_on("G", "m-1", Some(named), &confirmed)
            .unwrap();
        assert_eq!(
            (judged.id.as_str(), judged.verdict),
            ("m-1-1", Some(confirmed))
        );
    }

    fn a_probe_and_a_recommendation_name_the_run_they_judge(store: &dyn Store) {
        let registry = verifying_behind_a_lost_attempt(store);
        let advice = MissionVerdict::new(OutcomeVerdict::Confirmed, "charge:x", NOW, None);
        assert!(matches!(
            registry.request_probe_on("G", "m-1", Some("m-1-2"), NOW),
            Err(RunError::WrongRun { verifying: Some(run), .. }) if run == "m-1-1"
        ));
        assert!(matches!(
            registry.record_recommendation_on("G", "m-1", Some("m-1-2"), &advice),
            Err(RunError::WrongRun { .. })
        ));
        assert_eq!(
            registry.run("m-1-1").unwrap().unwrap().probe_requested,
            None
        );

        let probed = registry.request_probe("G", "m-1", NOW).unwrap();
        assert_eq!(
            (probed.id.as_str(), probed.probe_requested),
            ("m-1-1", Some(NOW))
        );
        let advised = registry
            .record_recommendation_on("G", "m-1", Some("m-1-1"), &advice)
            .unwrap();
        assert_eq!(advised.recommendation, Some(advice));
        assert_eq!(
            registry.run("m-1-2").unwrap().unwrap().probe_requested,
            None
        );
    }

    fn a_word_on_a_run_whose_brief_moved_is_refused(store: &dyn Store) {
        let registry = store.handle();
        registry.submit_brief(&brief("fence")).unwrap();
        let first = registry
            .claim_with_lease(None, "station-a", TTL, LeaseMeta::default())
            .unwrap()
            .unwrap();
        let opened = registry
            .open_run_at(
                NewRun::builder("v-1", "m-1", "station-a")
                    .operation("G")
                    .brief(BriefGeneration::of(&first))
                    .build(),
                TTL,
                NOW,
            )
            .unwrap();
        registry
            .write_fenced(
                "v-1",
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default().result(RunResult::new(MissionState::Verifying)),
            )
            .unwrap();
        // While the claim stands the holder's Run takes the word.
        registry
            .request_probe_on("G", "m-1", Some("v-1"), NOW)
            .unwrap();

        let lapsed = lapse(registry.as_ref(), first.key(), "station-a");
        registry.recover(&lapsed, 3, "station-b").unwrap();
        registry
            .claim_with_lease(None, "station-b", TTL, LeaseMeta::default())
            .unwrap()
            .unwrap();
        let verdict = MissionVerdict::new(OutcomeVerdict::Disputed, "person-1", NOW, None);
        for result in [
            registry.request_probe_on("G", "m-1", Some("v-1"), NOW + 1.0),
            registry.record_verdict_on("G", "m-1", Some("v-1"), &verdict),
            registry.record_verdict("G", "m-1", &verdict),
        ] {
            assert!(
                matches!(
                    result,
                    Err(RunError::BriefMoved {
                        generation: 2,
                        launched: 1,
                        ..
                    })
                ),
                "{result:?}"
            );
        }
        assert_eq!(registry.run("v-1").unwrap().unwrap().verdict, None);
    }

    fn an_outcome_is_filed_only_for_a_run_of_the_window_the_brief_is_queued_for(store: &dyn Store) {
        let registry = store.handle();
        registry.submit_brief(&brief("window")).unwrap();
        let lease = registry
            .claim_with_lease(None, "station-a", TTL, LeaseMeta::default())
            .unwrap()
            .unwrap();
        let key = lease.key().to_owned();
        let claimed = registry.read_claimed(&key).unwrap().unwrap();
        let open = |id: &str, mission: &str, number: u32, window: Option<&str>| {
            let mut new = NewRun::builder(id, mission, "station-a")
                .operation("G")
                .number(number, None);
            if let Some(window) = window {
                new = new.window(window);
            }
            registry.open_run_at(new.build(), TTL, NOW).unwrap();
        };
        // An earlier window's Run, another Mission's Run, and a Run nobody registered.
        open("w-earlier", &key, 1, Some("20261201T0300Z"));
        open("w-other", "other-mission", 1, None);
        let outcome = crate::MissionOutcome::bare(true);
        let finish = |run: &str| {
            registry
                .finish_run(&claimed, &outcome, true, None, Some("station-a"), run)
                .unwrap()
        };
        for run in ["w-earlier", "w-other", "w-unregistered"] {
            assert!(!finish(run), "{run} answers another window or Mission");
        }
        let filed = registry.filed_brief(&key).unwrap().unwrap();
        assert_eq!(
            filed.state,
            crate::BriefState::Claimed,
            "nothing was filed: {filed:?}"
        );
        assert!(registry.lease(&key).unwrap().is_some());

        open("w-now", &key, 2, None);
        assert!(finish("w-now"));
        let filed = registry.filed_brief(&key).unwrap().unwrap();
        assert_eq!(filed.state, crate::BriefState::Done, "{filed:?}");
    }

    fn the_outcome_of_a_sleepers_run_is_filed_though_only_a_standing_ones_names_its_window(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        for (id, standing, window) in [
            ("ordinary", false, None),
            ("standing", true, Some("20261202T0300Z")),
        ] {
            let mut queued = brief(id);
            queued.data.sleeper = Some(crate::directorates::registry::brief_data::SleeperOrigin {
                operation: "G".to_owned(),
                name: id.to_owned(),
                window: "20261202T0300Z".to_owned(),
                manual: None,
                event: None,
                standing,
                resume: false,
                definition: None,
                sweep: None,
            });
            registry.submit_brief(&queued).unwrap();
            let lease = registry
                .claim_with_lease(None, "station-a", TTL, LeaseMeta::default())
                .unwrap()
                .unwrap();
            let claimed = registry.read_claimed(lease.key()).unwrap().unwrap();
            let run = format!("s-{id}");
            let mut new = NewRun::builder(&run, lease.key(), "station-a").operation("G");
            if let Some(window) = window {
                new = new.window(window);
            }
            registry.open_run_at(new.build(), TTL, NOW).unwrap();
            let outcome = crate::MissionOutcome::bare(true);
            assert!(
                registry
                    .finish_run(&claimed, &outcome, true, None, Some("station-a"), &run)
                    .unwrap(),
                "{id}"
            );
        }
    }

    /// The brief `id` of a standing Sleeper for the window `20261202T0300Z`, entered in `registry`.
    fn standing_brief(registry: &dyn RegistryBackend, id: &str) -> String {
        let mut queued = brief(id);
        queued.data.sleeper = Some(crate::directorates::registry::brief_data::SleeperOrigin {
            operation: "G".to_owned(),
            name: id.to_owned(),
            window: "20261202T0300Z".to_owned(),
            manual: None,
            event: None,
            standing: true,
            resume: false,
            definition: None,
            sweep: None,
        });
        registry.submit_brief(&queued).unwrap();
        queued.key()
    }

    fn a_lost_window_is_refiled_only_by_a_run_of_its_own(store: &dyn Store) {
        use crate::directorates::registry::store::window_run;
        let registry = store.handle();
        let key = standing_brief(registry.as_ref(), "refiled");
        let open = |id: &str, number: u32, window: &str| {
            let new = NewRun::builder(id, key.as_str(), "station-a")
                .operation("G")
                .number(number, None)
                .window(window)
                .build();
            registry.open_run_at(new, TTL, NOW).unwrap();
        };
        let latest = || {
            window_run(registry.as_ref(), &key, &key)
                .unwrap()
                .map(|run| run.id)
        };
        open("r-last", 1, "20261201T0300Z");
        assert_eq!(latest(), None, "the queued window has no Run yet");
        registry
            .claim_with_lease(None, "station-a", TTL, LeaseMeta::default())
            .unwrap()
            .unwrap();
        let lapsed = lapse(registry.as_ref(), &key, "station-a");
        registry.recover(&lapsed, 0, "station-b").unwrap();
        let done = crate::MissionOutcome::bare(true);
        for run in ["r-last", "r-unregistered"] {
            let refiled = registry.refile_lost(&key, &done, true, Some(run)).unwrap();
            assert!(!refiled, "{run}");
        }
        assert_eq!(latest(), None, "nor has the window filed lost");
        let filed = registry.filed_brief(&key).unwrap().unwrap();
        assert_eq!(filed.state, crate::BriefState::Failed, "{filed:?}");
        assert!(filed.outcome.is_some_and(|outcome| outcome.is_lost()));

        open("r-now", 2, "20261202T0300Z");
        assert_eq!(latest().as_deref(), Some("r-now"));
        assert!(
            registry
                .refile_lost(&key, &done, true, Some("r-now"))
                .unwrap()
        );
        let filed = registry.filed_brief(&key).unwrap().unwrap();
        assert_eq!(filed.state, crate::BriefState::Done, "{filed:?}");
    }

    fn a_windows_results_leave_a_later_windows_run_alone(store: &dyn Store) {
        let registry = store.handle();
        for (number, window) in [(1, "a"), (2, "b"), (3, "b"), (4, "c")] {
            let id = format!("w-{number}");
            let new = NewRun::builder(id.as_str(), "mission-1", "station-a")
                .number(number, None)
                .window(window)
                .build();
            let opened = registry.open_run_at(new, TTL, NOW).unwrap();
            let update = RunUpdate::default()
                .result(RunResult::new(MissionState::Queued))
                .status(RunStatus::Ended);
            registry
                .write_fenced(&id, "station-a", opened.fence, NOW, None, update)
                .unwrap();
        }
        let settle = |window: &str| {
            let done = RunResult::new(MissionState::Done);
            let over = RunResult::new(MissionState::Abandoned);
            registry
                .settle_results("mission-1", Some(window), &done, &over)
                .unwrap()
        };
        let states = || {
            [1, 2, 3, 4].map(|number| {
                let run = registry.run(&format!("w-{number}")).unwrap().unwrap();
                run.result.unwrap().state.to_string()
            })
        };
        assert_eq!(settle("b"), 3);
        assert_eq!(states(), ["abandoned", "abandoned", "done", "queued"]);
        // A window no Run answered: the Run still open is an earlier one's.
        assert_eq!(settle("d"), 1);
        assert_eq!(states(), ["abandoned", "abandoned", "done", "abandoned"]);
    }

    fn every_start_is_recorded_with_its_prompt_and_kept_within_bounds(store: &dyn Store) {
        use crate::directorates::registry::limits::RegistryLimits;
        let registry = store.handle_with(RegistryLimits {
            runs: RunLimits {
                start_entries: Limit::at(2),
                prompt_excerpt_chars: Limit::at(8),
                ..RunLimits::default()
            },
            ..RegistryLimits::default()
        });
        let prompt = "\u{e9}".repeat(20);
        let first = RunStart::new(
            NOW,
            "claude",
            "station-a",
            RunHistory::Fresh,
            PromptRecord::new(&prompt, 8),
        );
        let opened = registry
            .open_run_at(
                new_run().into_builder().start(first.clone()).build(),
                TTL,
                NOW,
            )
            .unwrap();
        assert_eq!(opened.starts, vec![first.clone()]);
        assert_eq!(
            registry.run("s-1").unwrap().unwrap().starts,
            vec![first.clone()]
        );
        assert_eq!(first.prompt.excerpt.chars().count(), 8);
        assert_eq!((first.prompt.chars, first.prompt.sha256.len()), (20, 64));
        assert_eq!(first.history, RunHistory::Fresh);

        let resumed = |at: f64, history: RunHistory| {
            RunStart::new(
                at,
                "codex",
                "station-b",
                history,
                // The Registry cuts an excerpt a caller left longer than its limit.
                PromptRecord::new("carry on carry on", 100),
            )
        };
        let second = resumed(
            NOW + 1.0,
            RunHistory::Resumed {
                provider_id: "p-1".to_owned(),
            },
        );
        let written = registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW + 1.0,
                None,
                RunUpdate::default().started(second.clone()),
            )
            .unwrap();
        assert_eq!(written.starts.len(), 2);
        let kept = &written.starts[1];
        assert!(matches!(kept.history, RunHistory::Resumed { .. }));
        assert_eq!(kept.prompt.excerpt, "carry on");
        assert_eq!(kept.prompt.chars, 17);
        assert_eq!(kept.prompt.sha256, second.prompt.sha256);

        let third = resumed(
            NOW + 2.0,
            RunHistory::HandOff {
                run: "s-0".to_owned(),
            },
        );
        let last = registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW + 2.0,
                None,
                RunUpdate::default().started(third),
            )
            .unwrap();
        assert_eq!(
            last.starts.iter().map(|start| start.at).collect::<Vec<_>>(),
            [NOW + 1.0, NOW + 2.0],
            "the oldest start goes first"
        );
        assert_eq!(registry.run("s-1").unwrap().unwrap(), last);
    }

    fn a_final_report_is_kept_by_its_run_and_cut_when_long(store: &dyn Store) {
        let registry = store.handle();
        assert_eq!(registry.final_report("s-1").unwrap(), None);
        let first = FinalReport::new("s-1", "m-1", "first", NOW, Limit::at(64));
        let by = "station-a";
        let nobody = registry.file_final_report(&first, by, 1);
        assert!(matches!(nobody, Err(RunError::NotFound)), "{nobody:?}");
        let fence = registry.open_run_at(new_run(), TTL, NOW).unwrap().fence;
        registry.file_final_report(&first, by, fence).unwrap();
        assert_eq!(registry.final_report("s-1").unwrap().as_ref(), Some(&first));
        let later = FinalReport::new("s-1", "m-1", "later turn", NOW + 1.0, Limit::at(64));
        registry.file_final_report(&later, by, fence).unwrap();
        assert_eq!(registry.final_report("s-1").unwrap(), Some(later));
        assert_eq!(registry.final_report("s-2").unwrap(), None);

        let limit = Limit::at(32);
        let cut = FinalReport::new("s-2", "m-1", &"\u{e9}".repeat(100), NOW, limit);
        assert!(cut.text.ends_with(CUT_MARKER), "{}", cut.text);
        assert!(limit.allows(cut.text.len()), "{}", cut.text.len());
        let whole = FinalReport::new("s-2", "m-1", &"x".repeat(32), NOW, limit);
        assert_eq!(whole.text.len(), 32, "at the limit is not cut");

        let over = FinalReport::new(
            "s-3",
            "m-1",
            &"x".repeat(RunLimits::default().final_report_bytes.or_max() + 1),
            NOW,
            Limit::UNBOUNDED,
        );
        let refused = registry.file_final_report(&over, by, fence);
        assert!(
            matches!(&refused, Err(RunError::Io(error)) if error.kind() == io::ErrorKind::InvalidInput),
            "{refused:?}"
        );
        assert!(registry.final_report("../x").is_err());
    }

    fn a_station_whose_run_was_taken_over_does_not_replace_its_report(store: &dyn Store) {
        let registry = store.handle();
        let said = |text: &str| FinalReport::new("s-1", "mission-1", text, NOW, Limit::at(64));
        let first = registry.open_run_at(new_run(), TTL, NOW).unwrap();
        registry
            .file_final_report(&said("first"), "station-a", first.fence)
            .unwrap();
        let after = NOW + TTL.as_secs_f64() + 1.0;
        let taken = registry
            .take_run_at("s-1", "station-b", TTL, after)
            .unwrap();
        registry
            .file_final_report(&said("second"), "station-b", taken.fence)
            .unwrap();
        for (station, fence) in [("station-a", first.fence), ("station-b", first.fence)] {
            let late = registry.file_final_report(&said("late"), station, fence);
            assert!(matches!(late, Err(RunError::Stale)), "{late:?}");
        }
        assert_eq!(
            registry.final_report("s-1").unwrap().unwrap().text,
            "second"
        );
    }

    fn a_result_is_dated_from_when_the_run_first_reported_its_state(store: &dyn Store) {
        let registry = store.handle();
        let opened = registry.open_run_at(new_run(), TTL, NOW).unwrap();
        let write = |state: &str, at: f64| {
            registry
                .write_fenced(
                    "s-1",
                    "station-a",
                    opened.fence,
                    at,
                    None,
                    RunUpdate::default().result(RunResult::new(state)),
                )
                .unwrap()
                .result
                .unwrap()
        };
        let base = NOW as u64;
        assert_eq!(write("working", NOW + 10.0).since, Some(base + 10));
        assert_eq!(write("verifying", NOW + 20.0).since, Some(base + 20));
        assert_eq!(
            write("verifying", NOW + 90.0).since,
            Some(base + 20),
            "a state written again keeps its date"
        );
        let read = registry.run("s-1").unwrap().unwrap().result.unwrap();
        assert_eq!(
            (read.state.as_str(), read.since),
            ("verifying", Some(base + 20))
        );
    }

    fn a_run_keeps_its_agent_times_and_the_result_of_its_last_write(store: &dyn Store) {
        let registry = store.handle();
        let launch = RunLaunch::new("claude", "pipe", "/w").agent(Some("007".to_owned()));
        let opened = registry
            .open_run_at(new_run().into_builder().launch(launch).build(), TTL, NOW)
            .unwrap();
        assert_eq!(opened.opened_at, Some(NOW));
        assert_eq!((opened.closed_at, opened.result.clone()), (None, None));

        let blocked = registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW + 10.0,
                None,
                RunUpdate::default().result(
                    RunResult::new(MissionState::Blocked)
                        .reason(Some("green-ink".to_owned()))
                        .denied_tools(2)
                        .changes(Some(3)),
                ),
            )
            .unwrap();
        assert_eq!(blocked.closed_at, None, "still open");
        let result = blocked.result.unwrap();
        assert_eq!(
            (
                result.state.as_str(),
                result.reason.as_deref(),
                result.denied_tools,
                result.changes
            ),
            ("blocked", Some("green-ink"), 2, Some(3))
        );

        // A state a later build wrote is kept and read back as its word, and ends nothing.
        let word = "a-state-from-a-later-build";
        registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW + 80.0,
                None,
                RunUpdate::default().result(RunResult::new(word)),
            )
            .unwrap();
        let read = registry.run("s-1").unwrap().unwrap();
        assert_eq!(read.closed_at, None);
        assert_eq!(
            read.result.unwrap().state,
            ResultState::Other(word.to_owned())
        );

        let ended = registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW + 90.0,
                None,
                RunUpdate::default()
                    .result(RunResult::new(MissionState::Done).changes(Some(0)))
                    .status(RunStatus::Ended),
            )
            .unwrap();
        assert_eq!(ended.closed_at, Some(NOW + 90.0));
        let read = registry.run("s-1").unwrap().unwrap();
        assert_eq!(read, ended);
        let result = read.result.unwrap();
        assert_eq!(result.state, MissionState::Done);
        assert_eq!(
            result.changes,
            Some(0),
            "no changes is kept apart from no report"
        );
        assert_eq!(
            read.launch.unwrap().agent.as_deref(),
            Some("007"),
            "the Agent is stored with the launch"
        );
    }

    fn a_lost_run_reports_its_mission_queued_not_working(store: &dyn Store) {
        let registry = store.handle();
        let opened = registry.open_run_at(new_run(), TTL, NOW).unwrap();
        registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default().result(RunResult::new(MissionState::Working)),
            )
            .unwrap();
        let lost = registry
            .lose_run_at("s-1", "Station station-a went dark", NOW + 120.0)
            .unwrap();
        let result = lost.result.expect("a lost run keeps a result");
        assert_eq!(result.state, MissionState::Queued);
        assert_eq!(result.reason.as_deref(), Some(LOST_REASON));
        assert_eq!(
            registry.run("s-1").unwrap().unwrap().result.unwrap().state,
            MissionState::Queued
        );
    }

    fn a_lost_run_keeps_how_it_ended_and_when_it_was_last_active(store: &dyn Store) {
        let registry = store.handle();
        let opened = registry.open_run_at(new_run(), TTL, NOW).unwrap();
        registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default().ended(RunEnd::exit_code(137), Some(NOW - 30.0)),
            )
            .unwrap();
        registry
            .lose_run_at("s-1", "its harness exited with code 137", NOW + 120.0)
            .unwrap();
        let read = registry.run("s-1").unwrap().unwrap();
        assert_eq!(read.status, RunStatus::Lost);
        assert_eq!(read.ended_by, Some(RunEnd::exit_code(137)));
        assert_eq!(read.last_activity_at, Some(NOW - 30.0));
    }

    fn a_station_that_takes_a_run_over_does_not_inherit_the_end_its_holder_wrote(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        let opened = registry.open_run_at(new_run(), TTL, NOW).unwrap();
        // The holder wrote how it saw the harness end, but did not get to mark the Run lost.
        registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default().ended(RunEnd::exit_code(9), Some(NOW - 5.0)),
            )
            .unwrap();
        // Its renewal of its own lease keeps what it wrote.
        let renewed = registry
            .take_run_at("s-1", "station-a", TTL, NOW + 10.0)
            .unwrap();
        assert_eq!(renewed.ended_by, Some(RunEnd::exit_code(9)));
        // Another Station that takes the lapsed lease starts with none of it.
        let taken = registry
            .take_run_at("s-1", "station-b", TTL, NOW + 500.0)
            .unwrap();
        assert_eq!((taken.ended_by, taken.last_activity_at), (None, None));
    }

    fn a_run_lost_with_no_end_written_lost_its_station(store: &dyn Store) {
        let registry = store.handle();
        registry.open_run_at(new_run(), TTL, NOW).unwrap();
        let lost = registry
            .lose_run_at("s-1", "Station station-a went dark", NOW + 120.0)
            .unwrap();
        assert_eq!(lost.ended_by, Some(RunEnd::new(RunEndKind::StationGone)));
        assert_eq!(lost.last_activity_at, None);
    }

    fn settling_results_ends_every_closed_run_still_reporting_work(store: &dyn Store) {
        let registry = store.handle();
        for (id, number, state, status) in [
            ("s-1", 1, "verifying", RunStatus::Ended),
            ("s-2", 2, "verifying", RunStatus::Ended),
            ("s-3", 3, "verifying", RunStatus::Ended),
            ("o-1", 1, "verifying", RunStatus::Ended),
        ] {
            let mission = if id == "o-1" {
                "mission-2"
            } else {
                "mission-1"
            };
            let opened = registry
                .open_run_at(
                    NewRun::builder(id, mission, "station-a")
                        .number(number, None)
                        .build(),
                    TTL,
                    NOW,
                )
                .unwrap();
            registry
                .write_fenced(
                    id,
                    "station-a",
                    opened.fence,
                    NOW,
                    None,
                    RunUpdate::default()
                        .result(RunResult::new(state))
                        .status(status),
                )
                .unwrap();
        }
        // The third run is still working under a live lease: nobody ends it.
        let live = registry
            .open_run_at(
                NewRun::builder("s-4", "mission-1", "station-a")
                    .number(4, None)
                    .build(),
                TTL,
                NOW,
            )
            .unwrap();
        assert!(live.leased_at(NOW));

        let changed = registry
            .settle_results(
                "mission-1",
                None,
                &RunResult::new(MissionState::Done),
                &RunResult::new(MissionState::Abandoned).reason(Some("superseded".to_owned())),
            )
            .unwrap();
        assert_eq!(changed, 3);
        let state = |id: &str| {
            registry
                .run(id)
                .unwrap()
                .unwrap()
                .result
                .map(|result| result.state)
        };
        assert_eq!(
            state("s-1"),
            Some(ResultState::Known(MissionState::Abandoned))
        );
        assert_eq!(
            state("s-2"),
            Some(ResultState::Known(MissionState::Abandoned))
        );
        // The highest run, s-4, is not closed; s-3 is before it.
        assert_eq!(
            state("s-3"),
            Some(ResultState::Known(MissionState::Abandoned))
        );
        assert_eq!(state("s-4"), None);
        // Another Mission is untouched, and settling again changes nothing.
        assert_eq!(
            state("o-1"),
            Some(ResultState::Known(MissionState::Verifying))
        );
        assert_eq!(
            registry
                .settle_results(
                    "mission-1",
                    None,
                    &RunResult::new(MissionState::Done),
                    &RunResult::new(MissionState::Abandoned)
                )
                .unwrap(),
            0
        );
    }

    fn healing_ends_the_earlier_runs_of_a_mission_whose_latest_run_ended(store: &dyn Store) {
        let registry = store.handle();
        for (id, mission, number, state) in [
            ("h-1", "mission-1", 1, "verifying"),
            ("h-2", "mission-1", 2, "verifying"),
            ("h-3", "mission-1", 3, "done"),
            // Its latest Run is still verifying, so nothing is over.
            ("w-1", "mission-2", 1, "verifying"),
            ("w-2", "mission-2", 2, "verifying"),
            // Waiting in the queue again.
            ("q-1", "mission-3", 1, "verifying"),
            ("q-2", "mission-3", 2, "done"),
        ] {
            let opened = registry
                .open_run_at(
                    NewRun::builder(id, mission, "station-a")
                        .number(number, None)
                        .build(),
                    TTL,
                    NOW,
                )
                .unwrap();
            registry
                .write_fenced(
                    id,
                    "station-a",
                    opened.fence,
                    NOW,
                    None,
                    RunUpdate::default()
                        .result(RunResult::new(state))
                        .status(RunStatus::Ended),
                )
                .unwrap();
        }
        let heal = |registry: &dyn RegistryBackend| {
            heal_superseded(
                registry,
                &registry.runs().unwrap(),
                |mission| mission == "mission-3",
                |_| true,
                "station:a",
                "station:a",
                NOW,
            )
        };
        assert_eq!(heal(&*registry), 2);
        let state = |id: &str| registry.run(id).unwrap().unwrap().result.unwrap();
        for id in ["h-1", "h-2"] {
            let result = state(id);
            assert_eq!(result.state, MissionState::Abandoned);
            assert_eq!(result.reason.as_deref(), Some("superseded"));
        }
        assert_eq!(state("h-3").state, MissionState::Done);
        assert_eq!(state("w-1").state, MissionState::Verifying);
        assert_eq!(state("q-1").state, MissionState::Verifying);
        let audits = registry.audit_records().unwrap();
        assert_eq!(
            audits
                .iter()
                .filter(|entry| entry.action == "run.heal" && entry.target == "mission-1")
                .count(),
            1
        );
        // Healed once, nothing remains to heal.
        assert_eq!(heal(&*registry), 0);
    }

    fn status_changes_are_fenced_and_an_ended_run_is_closed(store: &dyn Store) {
        let registry = store.handle();
        let opened = registry.open_run_at(new_run(), TTL, NOW).unwrap();
        let parked = registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default()
                    .status(RunStatus::Parked)
                    .parked_until(NOW + 3_600.0),
            )
            .unwrap();
        assert_eq!(parked.status, RunStatus::Parked);
        assert_eq!(parked.parked_until, Some(NOW + 3_600.0));
        let active = registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default().status(RunStatus::Active),
            )
            .unwrap();
        assert_eq!(active.parked_until, None);
        registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default().status(RunStatus::Ended),
            )
            .unwrap();
        assert!(matches!(
            registry.take_run_at("s-1", "station-b", TTL, NOW + 1_000.0),
            Err(RunError::Ended)
        ));
        assert!(matches!(
            registry.write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default()
            ),
            Err(RunError::Ended)
        ));
    }

    fn only_a_lapsed_run_is_lost_and_its_holder_is_fenced_out(store: &dyn Store) {
        let registry = store.handle();
        let opened = registry.open_run_at(new_run(), TTL, NOW).unwrap();
        assert!(matches!(
            registry.lose_run_at("s-1", "gone dark", NOW + 30.0),
            Err(RunError::HeldBy(holder)) if holder == "station-a"
        ));

        let lost = registry
            .lose_run_at("s-1", "Station station-a went dark", NOW + 120.0)
            .unwrap();
        assert_eq!(lost.status, RunStatus::Lost);
        assert_eq!(lost.lost.as_deref(), Some("Station station-a went dark"));
        assert!(lost.fence > opened.fence);
        assert!(!lost.leased_at(NOW));

        // The old holder is refused, and nobody can take or lose it again.
        assert!(matches!(
            registry.write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW + 130.0,
                Some(TTL),
                RunUpdate::default()
            ),
            Err(RunError::Stale)
        ));
        assert!(matches!(
            registry.take_run_at("s-1", "station-b", TTL, NOW + 130.0),
            Err(RunError::Ended)
        ));
        assert!(matches!(
            registry.lose_run_at("s-1", "again", NOW + 130.0),
            Err(RunError::Ended)
        ));
    }

    fn the_holder_records_launch_recent_events_and_checkpoints_within_bounds(store: &dyn Store) {
        let registry = store.handle();
        let launch = RunLaunch::new("claude", "pty", "/srv/work")
            .model(Some("sonnet".to_owned()), None)
            .mode(ExecutionMode::Field)
            .runner("key-1");
        let opened = registry
            .open_run_at(
                new_run().into_builder().launch(launch.clone()).build(),
                TTL,
                NOW,
            )
            .unwrap();
        assert_eq!(opened.launch.as_ref(), Some(&launch));

        let many = (0..20 + 5)
            .map(|index| format!("event {index} {}", "x".repeat(300)))
            .collect::<Vec<_>>();
        let checkpoint = SafeHouseCheckpoint {
            remote: "origin".to_owned(),
            branch: "mission-1".to_owned(),
            commit: "c0ffee".to_owned(),
            base: Some("base".to_owned()),
        };
        let written = registry
            .write_fenced(
                "s-1",
                "station-a",
                opened.fence,
                NOW,
                None,
                RunUpdate::default()
                    .recent(many)
                    .checkpoint(checkpoint.clone(), NOW + 1.0),
            )
            .unwrap();
        assert_eq!(written.recent.len(), 20);
        assert!(written.recent[0].starts_with("event 5 "));
        assert!(
            written
                .recent
                .iter()
                .all(|line| line.chars().count() == 300)
        );
        assert_eq!(written.checkpoint, Some(checkpoint));
        assert_eq!(written.checkpointed_at, Some(NOW + 1.0));
        assert_eq!(registry.run("s-1").unwrap().unwrap(), written);
    }

    fn the_latest_run_is_the_highest_run(store: &dyn Store) {
        let registry = store.handle();
        assert_eq!(registry.latest_run("mission-1").unwrap(), None);
        registry.open_run_at(new_run(), TTL, NOW).unwrap();
        registry
            .open_run_at(
                NewRun::builder("s-0", "mission-1", "station-b")
                    .number(2, Some("s-1".to_owned()))
                    .build(),
                TTL,
                NOW,
            )
            .unwrap();
        registry
            .open_run_at(NewRun::new("s-9", "mission-2", "station-b"), TTL, NOW)
            .unwrap();
        let latest = registry.latest_run("mission-1").unwrap().unwrap();
        assert_eq!((latest.id.as_str(), latest.number), ("s-0", 2));
    }

    #[test]
    fn records_written_before_adoption_still_load() {
        let root = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(root.path());
        registry.open_run_at(new_run(), TTL, NOW).unwrap();
        let path = registry.run_path("s-1");
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let object = value.as_object_mut().unwrap();
        for key in ["launch", "recent", "checkpoint", "checkpointed_at", "lost"] {
            object.remove(key);
        }
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let record = registry.run("s-1").unwrap().unwrap();
        assert_eq!((record.launch, record.recent.len()), (None, 0));
    }

    #[test]
    fn a_run_keeps_what_it_ran_on_and_under_and_an_older_record_reads() {
        use crate::directorates::m::roster::RouteRef;

        let root = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(root.path());
        let ran_on = RanOn::new(
            Some("9".to_owned()),
            RouteRef::new("claude", Some("opus".to_owned()), Some("team".to_owned())),
        );
        let new = NewRun::builder("s-1", "mission-1", "station-a")
            .ran_on(ran_on.clone())
            .restrictions(vec![Restriction::Proposals, Restriction::Issues])
            .build();
        let opened = registry.open_run_at(new, TTL, NOW).unwrap();
        assert_eq!(opened.ran_on.as_ref(), Some(&ran_on));
        let read = registry.run("s-1").unwrap().unwrap();
        assert_eq!(read.ran_on, Some(ran_on));
        assert_eq!(
            read.restrictions,
            Some(vec![Restriction::Proposals, Restriction::Issues])
        );

        // A record written before they were kept has neither, and a policy that restricts
        // nothing is told apart from one never recorded.
        let path = registry.run_path("s-1");
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("ran_on");
        object.insert("restrictions".to_owned(), serde_json::json!([]));
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let record = registry.run("s-1").unwrap().unwrap();
        assert_eq!(
            (record.ran_on, record.restrictions),
            (None, Some(Vec::new()))
        );
        let object = value.as_object_mut().unwrap();
        object.remove("restrictions");
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(registry.run("s-1").unwrap().unwrap().restrictions, None);
    }

    #[test]
    fn a_finding_counts_as_coverage_only_for_the_run_and_window_it_was_read_for() {
        let mut run = opened_for_test("m-1", 2);
        run.window = Some("20261025T0300Z".to_owned());
        let start = 1_792_897_200.0;
        assert_eq!(run.coverage_start(), Some(start), "the window's start");
        run.window = Some("manual-20261025T030012Z".to_owned());
        run.opened_at = Some(7.0);
        assert_eq!(
            run.coverage_start(),
            Some(7.0),
            "a manual window has no start"
        );
        run.window = Some("20261025T0300Z".to_owned());

        let wanted = Deliverable::parse("branch:x").unwrap();
        let found = || Evidence::new(wanted.clone(), ProbeResult::Found, "there", start + 5.0);
        let id = run.id.clone();
        let cases = [
            (found(), Freshness::Unattributed),
            (
                found().produced_by("m-1.1", start, start + 5.0),
                Freshness::OtherRun,
            ),
            (
                found().produced_by(id.as_str(), start - 60.0, start - 30.0),
                Freshness::Before,
            ),
            (
                found().produced_by(id.as_str(), start, start + 5.0),
                Freshness::Fresh,
            ),
            (
                found()
                    .produced_by(id.as_str(), start, start + 5.0)
                    .reused(),
                Freshness::Prior,
            ),
        ];
        for (evidence, expected) in cases {
            assert_eq!(evidence.freshness(&run), expected, "{evidence:?}");
        }
        assert!(Freshness::Fresh.counts(false) && !Freshness::Prior.counts(false));
        let json = serde_json::to_string(&found()).unwrap();
        assert!(!json.contains("run") && !json.contains("prior"), "{json}");
    }

    #[test]
    fn a_run_record_with_the_old_field_names_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(root.path());
        registry.open_run_at(new_run(), TTL, NOW).unwrap();
        let path = registry.run_path("s-1");
        let stored = fs::read(&path).unwrap();
        for (old, new) in [
            ("session_id", "id"),
            ("attempt", "number"),
            ("provider_session_id", "provider_id"),
        ] {
            let mut value: serde_json::Value = serde_json::from_slice(&stored).unwrap();
            let object = value.as_object_mut().unwrap();
            let moved = object.remove(new).unwrap();
            object.insert(old.into(), moved);
            fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
            let refused = registry.run("s-1").unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{old}");
            assert!(refused.to_string().contains(old), "{old}: {refused}");
        }
        fs::write(&path, &stored).unwrap();
        assert!(registry.run("s-1").unwrap().is_some());
        object_with_unknown_key_still_refuses(&registry, &path);
    }

    fn object_with_unknown_key_still_refuses(registry: &FileRegistry, path: &std::path::Path) {
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .insert("never_a_field".into(), 1.into());
        fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(registry.run("s-1").is_err());
    }

    fn unsafe_ids_are_rejected_before_touching_the_filesystem(store: &dyn Store) {
        let registry = store.handle();
        for id in ["", "../escape", "a/b", ".hidden", &"x".repeat(129)] {
            assert!(matches!(
                registry.open_run_at(NewRun::new(id, "m", "station-a"), TTL, NOW),
                Err(RunError::Io(_))
            ));
        }
        assert!(registry.run("../escape").is_err());
    }
}

#[cfg(test)]
mod vocabulary_tests {
    use super::*;
    use ai6_diptel::{from_word, word_of};

    #[test]
    fn freshness_vocabulary() {
        for (variant, word) in [
            (Freshness::Fresh, "fresh"),
            (Freshness::Prior, "prior"),
            (Freshness::OtherRun, "other-run"),
            (Freshness::Before, "before"),
            (Freshness::Unattributed, "unattributed"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<Freshness>(word), Some(variant));
            assert_eq!(
                serde_json::to_string(&variant).unwrap(),
                format!("\"{word}\"")
            );
            assert_eq!(
                serde_json::from_str::<Freshness>(&format!("\"{word}\"")).unwrap(),
                variant
            );
        }
        assert!(serde_json::from_str::<Freshness>("\"unknown-word\"").is_err());
        assert_eq!(from_word::<Freshness>("unknown-word"), None);
    }

    #[test]
    fn rollover_cause_vocabulary() {
        for (variant, word) in [
            (RolloverCause::Missing, "missing"),
            (RolloverCause::Refused, "refused"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<RolloverCause>(word), Some(variant));
        }
        assert_eq!(from_word::<RolloverCause>("unknown-word"), None);
    }

    #[test]
    fn probe_result_vocabulary() {
        for (variant, word) in [
            (ProbeResult::Found, "found"),
            (ProbeResult::Missing, "missing"),
            (ProbeResult::Unused, "unused"),
            (ProbeResult::Unprobed, "unprobed"),
            (ProbeResult::Failed, "failed"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<ProbeResult>(word), Some(variant));
        }
        assert_eq!(from_word::<ProbeResult>("unknown-word"), None);
    }

    #[test]
    fn outcome_verdict_vocabulary() {
        for (variant, word) in [
            (OutcomeVerdict::Confirmed, "confirmed"),
            (OutcomeVerdict::Disputed, "disputed"),
            (OutcomeVerdict::FailedVerification, "failed-verification"),
            (OutcomeVerdict::Redispatch, "redispatch"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<OutcomeVerdict>(word), Some(variant));
        }
        assert_eq!(from_word::<OutcomeVerdict>("unknown-word"), None);
    }
}

#[cfg(test)]
mod result_state_tests {
    use super::*;

    /// A result written by this build or another reads and writes the same words, byte for byte,
    /// and a state this build does not know is kept, not refused.
    #[test]
    fn a_results_state_keeps_its_words_and_an_unknown_one_is_read() {
        let known =
            r#"{"state":"verifying","reason":"green-ink","denied_tools":2,"changes":1,"since":7}"#;
        let result: RunResult = serde_json::from_str(known).unwrap();
        assert_eq!(result.state, ResultState::Known(MissionState::Verifying));
        assert_eq!(serde_json::to_string(&result).unwrap(), known);

        let unknown = r#"{"state":"a-state-from-a-later-build","denied_tools":0}"#;
        let result: RunResult = serde_json::from_str(unknown).unwrap();
        assert_eq!(
            result.state,
            ResultState::Other("a-state-from-a-later-build".to_owned())
        );
        assert_eq!(result.state.known(), None);
        assert!(!result.state.ends());
        assert_eq!(
            serde_json::to_string(&result).unwrap(),
            r#"{"state":"a-state-from-a-later-build","denied_tools":0}"#
        );
        // Whatever a word is, it is read as it was.
        assert_eq!(
            ResultState::parse("Done"),
            ResultState::Other("Done".to_owned())
        );
    }

    #[test]
    fn only_the_four_ending_states_end() {
        for (state, ends) in [
            (MissionState::Done, true),
            (MissionState::Failed, true),
            (MissionState::Abandoned, true),
            (MissionState::Blown, true),
            (MissionState::Queued, false),
            (MissionState::Working, false),
            (MissionState::Held, false),
            (MissionState::Verifying, false),
        ] {
            assert_eq!(ResultState::from(state).ends(), ends, "{state:?}");
        }
    }
}
