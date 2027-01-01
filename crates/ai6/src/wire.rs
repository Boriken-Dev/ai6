// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The shapes Universal Exports serves for the board, Missions and Stations, and the body a
//! Station registers a Run with, each declared once.
//!
//! The gateway builds these and `serde` writes them; Outer Office's generated models
//! (`clients/outer-office/lib/wire/*.g.dart`) are written from their guatiao schemas by
//! `cargo run -p ai6 --features cli --example settings_reference`, so a field added here
//! reaches the app by regenerating, and `-- --check` fails until it does. A field a serde
//! attribute leaves out when empty or absent carries `#[map(default)]` (or is an `Option`),
//! which is what keeps the schema from requiring it.

pub mod access;
pub mod agents;
pub mod app_routes;
pub mod assistant_events;
pub mod assistant_proposals;
pub mod attach;
pub mod charges;
mod check_in;
pub mod compartments;
pub mod controls;
pub mod credential;
pub mod green_ink;
pub mod held;
pub mod issues;
pub mod keys;
pub mod ledger;
pub mod link;
pub mod login;
pub mod mcp_tokens;
mod members;
pub mod mission_proposals;
pub mod missions;
pub mod notes;
pub mod pages;
pub mod pairing;
pub mod policies;
pub mod pools;
pub mod purge;
pub mod quarantine;
pub mod quartermaster;
pub mod refusal;
pub mod reports;
pub mod reviews;
pub mod secret_prompts;
pub mod secrets;
pub mod sign_in;
pub mod sleepers;
pub mod station_host;
pub mod times;
pub mod trials;
pub mod vocabularies;
pub use ai6_api::OpaqueJson;
pub(crate) use members::Ordered;
#[cfg(feature = "daemon")]
pub(crate) use members::Outside;

pub use check_in::{
    AgentClearance, AgentRetirement, CertificateDue, ChargeCoverage, ChargeLiveness, CheckIn,
    ControlLiveness, CoverageState, FailedStart, ModelFound, NodeReport, PollFailure, PollStep,
    RunLiveness, SourcePollLiveness, SourcePollState,
};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::directorates::registry::run_waits::RunWait;
use crate::{
    AccountRef, Capabilities, ConfigStatus, Degradation, Evidence, EvidenceFlag, ExecutionMode,
    MissionUsage, MissionVerdict, OutcomeVerdict, ProbeReport, Provenance, RanLoadout,
    Requirements, Resources, Restriction, RouteRef, RunEnd, RunInput, RunStart, StationReport,
};
pub use ai6_diptel::station::{
    NoticeKind, RuleView, SettingFinding, SettingsClass, SettingsNotice, SettingsStatus,
};

/// Which of two things a condition is for the person: it waits for them, or it is worth their look.
///
/// A client that reads a word it does not know treats it as `worth_a_look`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, guatiao::Schema)]
#[serde(rename_all = "snake_case")]
#[map(rename_all = "snake_case")]
pub enum Attention {
    /// Something only a person can give: a decision, an answer, a sign-in.
    NeedsPerson,
    /// A fault or a change a person may want to see, with nothing waiting on them.
    #[default]
    WorthALook,
}

/// One Run entry returned by the public board API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct BoardRun {
    /// Project that owns the Mission.
    pub operation_id: String,
    /// AI6 Mission ID.
    pub mission_id: String,
    /// Provider-issued resumable Run ID.
    pub run_id: String,
    /// Latest Mission state, absent until the first lifecycle event.
    pub state: Option<String>,
    /// Why AI6 holds the Run in that state, when it says: `green-ink` while a step
    /// waits for a person's approval, `budget` after a spending limit.
    pub reason: Option<String>,
    /// Sequence of the latest lifecycle event, or zero before one arrives.
    pub sequence: u64,
    /// When the latest lifecycle event arrived, as Unix seconds; the most recently updated
    /// Run of a Mission carries the Mission's current state.
    pub updated_at: Option<f64>,
    /// The untrusted input the Run has read (`brief:source`, `cable:SENDER`,
    /// `tool:NAME`, `review`), from its Registry record; empty when it has read none.
    #[serde(default)]
    #[map(default)]
    pub exposure: Vec<String>,
    /// The Station that holds, or last held, the Run, from its Registry record; absent
    /// without a Registry or before the Station records the Run.
    pub station_id: Option<String>,
    /// Which of its Mission's Runs it is, from 1, from its Registry record: the board lists a
    /// Mission's latest Run, so this is also how many it has had. Absent for one not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// The Agent the Mission's published brief names; absent before the brief arrives or
    /// when it names none. Every Run of a Mission carries the same one.
    pub agent: Option<String>,
    /// What the Run is for the person, by the gateway's one rule: `needs_person` while it waits
    /// for one, `worth_a_look` when it stalled, failed or is held; absent when it needs neither.
    pub attention: Option<Attention>,
}

/// One registered Mission with the Runs known to Universal Exports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct BoardMission {
    /// Project that owns the Mission.
    pub operation_id: String,
    /// AI6 Mission ID: the Mission's UID when it came from the Registry.
    pub mission_id: String,
    /// What the Mission is called now; its ID when the Registry names it no other way.
    #[serde(default)]
    #[map(default)]
    pub handle: String,
    /// Runs registered for this Mission.
    pub runs: Vec<BoardRun>,
    /// Exact Mission brief and sanitized launch manifest published by AI6, when known.
    pub brief: Option<LaunchManifest>,
    /// Tokens and cost the Mission's Runs consumed, from the shared Registry ledger;
    /// absent until a provider reports usage.
    pub usage: Option<MissionUsage>,
    /// Every run at the Mission, first first, from the shared Run records; empty
    /// when no Run was recorded.
    #[serde(default)]
    pub history: Vec<MissionRun>,
    /// Tokens the Mission's conversation holds, an estimate: what the Runs that resumed one
    /// provider session took in (input, output, cache writes). The Station starts a fresh
    /// session with a summary once it reaches its compaction setting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_tokens: Option<u64>,
    /// Where a Mission with no Run stands: queued, waiting, retrying a start or failed
    /// before one; absent once it has a Run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<BoardPending>,
    /// Where the Mission stands in the Registry, which a delete may name (`if_revision`) to be
    /// refused when the Mission has moved on; given by the Mission's own route, not by lists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// How the Mission's filed brief stands, apart from the state its Runs last reported: its
    /// filed end, a person's verdict on it and the Station that holds or ended it; absent when
    /// the Registry names no filed brief for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<BoardDisposition>,
    /// The exposure the next Run of a standing Mission will start under, read from its
    /// Operation's policy now; absent for a Mission that is not standing. The last Run's own
    /// `restrictions` stay what that Run ran under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_exposure: Option<NextExposure>,
    /// What its Run waits for once its harness has stopped: a check of its result, by a charge or
    /// a person, or the end of a usage limit; absent for one that works or is settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<RunWait>,
}

/// What a standing Mission's next Run will be held to if it starts now: its Operation's
/// restrictions and the roster revision they were read at. A change to the policy reaches the
/// next Run; Runs that ended keep what they ran under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, guatiao::Schema)]
pub struct NextExposure {
    /// The restrictions the Operation's exposure policy holds an exposed Run to; empty for a
    /// policy that restricts nothing.
    pub restrictions: Vec<Restriction>,
    /// The roster revision the policy was read at, when the roster has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roster_revision: Option<String>,
}

impl NextExposure {
    /// The exposure `operation`'s next Run starts under, read from `roster`; `None` when the
    /// roster does not hold the Operation.
    pub fn of(
        roster: &crate::directorates::m::roster::Roster,
        operation: &str,
        roster_revision: Option<String>,
    ) -> Option<Self> {
        let operation = roster.operation(operation).ok()?;
        Some(Self {
            restrictions: operation.exposure.restrictions().collect(),
            roster_revision,
        })
    }
}

/// How a Mission's filed brief stands in the Registry: what a badge reads, not the state its
/// latest Run reported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct BoardDisposition {
    /// The filed brief's state: `new`, `held`, `claimed`, `done` or `failed`.
    pub state: String,
    /// How it ended once an end is filed: `done`, `failed`, `blown`, `abandoned`, `lost`,
    /// `refused`, `withdrawn` or `already_implemented`; absent while it has none.
    pub outcome: Option<String>,
    /// What a person found when they checked how it ended.
    pub verdict: Option<OutcomeVerdict>,
    /// The Station that holds its claim, else the one that filed its end; absent when neither
    /// is recorded.
    pub owner: Option<String>,
}

/// One run at a Mission: which Station ran it on which Theater, and how it stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct MissionRun {
    /// Which try at the Mission this is, starting at 1.
    pub number: u32,
    /// AI6's Run ID: the run's UID.
    pub run_id: String,
    /// The run's handle, `<mission handle>.<run>`, as the Mission was called when it
    /// opened.
    pub handle: Option<String>,
    /// The provider's Run ID, once issued.
    pub provider_id: Option<String>,
    /// The AI6 Run ID of the run this one replaced.
    pub predecessor: Option<String>,
    /// The Station that holds, or last held, the Run.
    pub station: String,
    /// The Theater the harness ran in.
    pub theater: Option<String>,
    /// `active`, `parked`, `ended` or `lost`.
    pub status: String,
    /// Why the run was lost; set only when `status` is `lost`.
    pub lost: Option<String>,
    /// How its harness was seen to end, when the run was lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_by: Option<RunEnd>,
    /// When its harness was last seen active, as Unix seconds, when the run was lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<f64>,
    /// The branch its work was last checkpointed to, when it was.
    pub checkpoint_branch: Option<String>,
    /// The handler, model and pool it ran on: as it was started, else as it was launched.
    pub route: Option<RouteRef>,
    /// The roster revision it was started on, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roster_revision: Option<String>,
    /// The restrictions its Operation's exposure policy held an exposed Run to when it started;
    /// absent for a Run recorded before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restrictions: Option<Vec<Restriction>>,
    /// The catalog loadouts it was handed at launch, in the order they combined, each with the
    /// revision of it then; empty for a Run recorded before this was kept, and for one handed
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loadouts: Vec<RanLoadout>,
    /// What a standing order's definition gave it; absent for a Run of any other brief. A
    /// finding in `evidence` carries `older_than_input` when what it found predates the Run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<RunInput>,
    /// The account it drew from, when it drew from a pool.
    pub account: Option<AccountRef>,
    /// How its Mission stood at the Run's last write (`done`, `failed`, ...), when recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// How many changes its safe house reported at the end: `0` for a Run that made none, absent
    /// when none was reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<u32>,
    /// What a person found when they checked how it ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<MissionVerdict>,
    /// What the Mission was to deliver, as `kind` or `kind:target`, once the run ended done
    /// and went to be verified.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default)]
    pub deliverables: Vec<String>,
    /// What the Station's probes found of those, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    /// The deliverables of a verifying run that the findings do not bear out, each with why: what
    /// a `done` is refused over, for a person as for a charge, unless they pass over it
    /// explicitly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default)]
    pub open_deliverables: Vec<missions::OpenDeliverable>,
    /// The findings among `evidence` that are not fresh coverage of this run: another Run's,
    /// read before its window, carried over from earlier work, or tied to no Run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_flags: Vec<EvidenceFlag>,
    /// When a probe was asked for, as Unix seconds, until the Station has run it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probe_requested: Option<f64>,
    /// What an Operation's charge at `desk` clearance advises for the verifying run, which a
    /// person confirms by deciding it the same way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<MissionVerdict>,
    /// Every start of the run, oldest first: the handler, Station, history and prompt each
    /// was given. The prompt's excerpt is data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starts: Vec<RunStart>,
    /// The last message its Agent ended a turn with, as data. Only one Mission's detail has it:
    /// each can be as long as `[registry.limits.runs] final_report_bytes`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_report: Option<String>,
}

/// AI6 Station overview derived from the shared check-in Registry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct StationBoard {
    /// Registered daemon Stations visible through an authorized Operation.
    pub stations: Vec<BoardStation>,
    /// Current elected Headquarters Station, when visible and its lease is live.
    pub headquarters_station: Option<String>,
    /// What keeps the gateway itself from being whole while it serves: a stored record it left
    /// out, a part of its settings file it refused. Empty when it is whole, and for a person who
    /// reads no Station.
    #[serde(default)]
    pub gateway_degraded: Vec<Degradation>,
    /// What the gateway's own settings are against the policy in force, reported to Station
    /// readers: the policy, the findings and the notices; absent for a person who reads no Station.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_settings: Option<SettingsStatus>,
    /// The Operations the person may read, from the Stations and the tree of Operations they
    /// publish, each with its nearest readable ancestor.
    #[serde(default)]
    pub operations: Vec<BoardOperation>,
}

/// One Operation on the board and where it sits in the tree as the person sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, guatiao::Schema)]
pub struct BoardOperation {
    /// Operation codename.
    pub operation_id: String,
    /// What the Operation is called (its project name); omitted when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The nearest Operation above it the person may read; `None` (omitted) for a root or
    /// when every ancestor is hidden from them, which are never named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// One daemon Station and the Operations it hosts for this user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct BoardStation {
    /// Daemon Station identity.
    pub station_id: String,
    /// The Agent handlers it has loaded, as it reported at check-in.
    #[serde(default)]
    #[map(default)]
    pub handlers: Vec<String>,
    /// Whether the latest check-in is within the 45-second health window.
    pub healthy: bool,
    /// Whether this Station currently holds the elected Headquarters lease.
    pub headquarters: bool,
    /// Unix timestamp of the last Station check-in.
    pub seen: f64,
    /// Station roles reported at check-in.
    pub roles: Vec<String>,
    /// Active runs reported at check-in.
    pub running: usize,
    /// Mission execution capacity reported at check-in.
    pub capacity: usize,
    /// Operations visible to this user that the Station can host.
    pub operations: Vec<String>,
    /// Theaters the Station reaches; its own host is always the `local` Theater.
    #[serde(default)]
    pub theaters: Vec<BoardTheater>,
    /// The host's CPUs, load and memory as the Station last sampled them, with the sample
    /// time; absent from a Station that does not report them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<Resources>,
    /// The configuration the Station runs: its roster revision, what it refused and which
    /// changed files wait for a restart; absent from a Station that does not report it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<ConfigStatus>,
    /// The latest report its Head of Station filed: a summary and typed findings; absent
    /// until one is filed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_of_station: Option<StationReport>,
    /// What the Station's configuration is against the policy in force: the policy's name, the
    /// findings (one per setting outside it, with the rule's layer and whether it reports or
    /// refuses) and the runtime notices. The findings of an Operation are those of the
    /// Operations the person may read; absent when the Station reports none or the caller may
    /// not read the Station.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<SettingsStatus>,
    /// What keeps the Station from being whole while it runs: a refused library, a Source it
    /// cannot poll or write to, Runs making no progress. Empty when it is whole; only a person
    /// who reads the Station sees it.
    #[serde(default)]
    pub degraded: Vec<Degradation>,
    /// For each Operation the person may read that has a checkout and no repository address,
    /// why its branches cannot be checked and the checkout's `origin` to confirm as the
    /// `repository` (redacted; shown, never used). Empty when every one has an address.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[map(default)]
    pub repository_notes: BTreeMap<String, String>,
    /// The Missions waiting in the Station's own queue, to start or to be resumed, of the
    /// Operations this user may read.
    #[serde(default)]
    pub queue: Vec<BoardQueueEntry>,
    /// How the polls of each Source go, of the Operations the person may read. Only the
    /// Headquarters Station polls, so any other has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default)]
    pub source_polls: Vec<BoardSourcePoll>,
    /// Set while the Station is off: since and until when, by whom and why. It takes no new
    /// Mission and nobody is woken for its silence; that it is off is shown wherever the Station is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<StationStopped>,
}

/// How the polls of one Source go, as the Station that polls it last reported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema, guatiao::ToValue)]
pub struct BoardSourcePoll {
    /// The Operation the Source is of.
    pub operation_id: String,
    /// The Source's name in it.
    pub source: String,
    /// `never_ran`, `running`, `ok` or `failed`.
    pub state: String,
    /// The interval between polls, in seconds.
    pub every: f64,
    /// When the last poll began, as Unix seconds; absent when none has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_started: Option<f64>,
    /// When a poll last finished, failed or not, as Unix seconds; absent when none has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_completed: Option<f64>,
    /// When a poll last succeeded, as Unix seconds; absent when none has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ok: Option<f64>,
    /// When it is polled next, as Unix seconds, while its tracker's rate limit holds it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred_until: Option<f64>,
    /// When how far it was read last moved, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_updated: Option<f64>,
    /// How the last finished poll failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<BoardPollFailure>,
}

/// How a Source's poll failed.
#[derive(
    Debug, Clone, PartialEq, Eq, Serialize, Deserialize, guatiao::Schema, guatiao::ToValue,
)]
pub struct BoardPollFailure {
    /// The step it failed at: `build`, `cursor`, `fetch`, `deliver` or `cursor-store`.
    pub step: String,
    /// What it said, on one bounded line; only for a person who reads the Station, since a tracker
    /// may name an address in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A Station that is off, as the board and the gateway name it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct StationStopped {
    /// When it is on again by itself, as Unix seconds of the Registry's clock; absent, it is off
    /// until it is turned on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<f64>,
    /// Why the Station is off.
    pub reason: String,
    /// Who turned it off.
    pub by: String,
    /// When it was turned off, as Unix seconds of the Registry's clock.
    pub at: f64,
}

impl From<crate::directorates::registry::stops::StationStop> for StationStopped {
    fn from(stop: crate::directorates::registry::stops::StationStop) -> Self {
        Self {
            until: stop.until,
            reason: stop.reason,
            by: stop.by,
            at: stop.at,
        }
    }
}

impl StationStopped {
    /// The one sentence every place a Station is shown says of it: "off since
    /// 2026-12-24T10:00:00Z, by alice: a new disk", or "off until ..." for one with a time.
    #[must_use]
    pub fn line(&self) -> String {
        use time::format_description::well_known::Rfc3339;
        let (word, second) = self
            .until
            .map_or(("since", self.at), |until| ("until", until));
        #[expect(clippy::cast_possible_truncation, reason = "whole seconds of a date")]
        let date = time::OffsetDateTime::from_unix_timestamp(second as i64)
            .ok()
            .and_then(|at| at.format(&Rfc3339).ok())
            .unwrap_or_else(|| format!("{second:.0}"));
        format!("off {word} {date}, by {}: {}", self.by, self.reason)
    }
}

/// `PUT /v1/user/stations/{id}/stopped`: turn a Station off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct StationStopRequest {
    /// For how many seconds; absent, until it is turned on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
    /// Why, as a person reads it later.
    pub reason: String,
}

/// One entry of a Station's own queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct BoardQueueEntry {
    /// The Mission, as the entry is named to `drop` and `reload` it.
    pub mission_id: String,
    /// The Operation it belongs to.
    pub operation_id: String,
    /// The Agent assigned, when there is one.
    #[serde(default)]
    pub agent: Option<String>,
    /// `queued` (waiting to start) or `recovering` (waiting to be resumed after a restart).
    pub state: String,
    /// Start tries that failed in a row.
    #[serde(default)]
    #[map(default)]
    pub failures: u32,
    /// Seconds until the next try, while it waits out a backoff.
    #[serde(default)]
    pub retry_in_secs: Option<f64>,
    /// Whether nothing but a person's act starts it, as `waiting` says: it has no next try.
    #[serde(default)]
    #[map(default)]
    pub needs_person: bool,
    /// Why it waits, when the Station knows.
    #[serde(default)]
    pub waiting: Option<String>,
}

/// One Theater a Station reaches, as the Station published it at check-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, guatiao::Schema)]
pub struct BoardTheater {
    /// Theater identifier.
    pub id: String,
    /// How the Station reaches it: `local`, `ssh` or `transport`.
    pub access: String,
    /// SSH host, for an `ssh` Theater.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The transport provider, for a `transport` Theater.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Theater labels.
    pub labels: BTreeMap<String, String>,
    /// What the Station's transport can do on the Theater: `terminal`, `run`, `files`,
    /// `forward`, and the host's `os` and `arch` when known. Absent from a Station that
    /// does not report it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    /// Where the harness may run: `auto`, `local` or `remote-hands`.
    #[map(default)]
    pub agents: String,
    /// How the Theater reaches the provider's API: `direct`, `proxy`, `station` or `none`.
    #[map(default)]
    pub egress: String,
    /// Harnesses installed on the Theater, as declared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default)]
    pub harnesses: Vec<String>,
    /// The directory a remote-hands Mission works in when its Operation names no path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workdir: Option<String>,
    /// Why the Station cannot reach the Theater now, when it cannot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// What the Theater's record is outside the policy in force: the Station's findings of
    /// section `theater:<id>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default)]
    pub findings: Vec<SettingFinding>,
    /// Credentials found on the Theater outside AI6's leases, which no policy rule covers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default)]
    pub notices: Vec<SettingsNotice>,
    /// What the Theater must have before Runs run there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires: Option<Requirements>,
    /// What the Station's last probe found there: versions, free space, unmet requirements.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<ProbeReport>,
    /// The Mission an ephemeral Theater was made for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_for: Option<String>,
    /// Its CPUs, load and memory as last sampled, with the sample time; absent until a
    /// sample succeeds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<Resources>,
    /// Runs the Station is running there; omitted when none.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[map(default)]
    pub runs: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// Mission instructions and non-secret launch metadata published by AI6.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Deserialize,
    Serialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
pub struct LaunchManifest {
    /// What to show beside the Mission ID: a person's title, or an issue's title as data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Exact task instructions provided to the configured Agent.
    pub prompt: String,
    /// Configured AI6 Agent identity, if assigned.
    pub agent_id: Option<String>,
    /// Configured Agent role assigned to the Mission, if specified.
    pub role_id: Option<String>,
    /// Guatiao AgentHandler provider identifier.
    pub handler_provider: String,
    /// Guatiao terminal provider identifier.
    pub terminal_provider: String,
    /// Absolute working directory used for the operation.
    pub working_directory: String,
    /// Model selected by the Agent configuration, if specified.
    pub model: Option<String>,
    /// Reasoning effort selected by the Agent configuration, if specified.
    pub effort: Option<String>,
    /// Environment variable names only; values are never published.
    pub environment_keys: Vec<String>,
    /// The Station that supervises the Run.
    pub station_id: String,
    /// The Theater the harness runs in, when the Station knows it.
    pub theater_id: Option<String>,
    /// Whether the harness runs on the Theater (`field`) or on the Station, acting on the
    /// Theater through its transport (`remote-hands`).
    pub mode: ExecutionMode,
    /// Where the Mission's brief came from (`origin` `operator`, `source`, `sleeper`,
    /// `proposal` or `registry_drop`, with who asked), as the Station recorded it; absent for
    /// a Mission started directly on a Station.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Provenance>,
}

/// Where a Mission with no Run stands, as the Registry last said.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct BoardPending {
    /// `queued` (waiting for a Station to start it) or `failed` (it failed before a harness
    /// started).
    pub state: String,
    /// `unplaced` (no Station has taken its brief), `waiting` (held back, with the reason),
    /// `retrying` (a start failed and will be tried again), `needs_person` (a start failed for a
    /// reason only a person's act ends, as `reason` says), `recovering` (waiting to be resumed
    /// after a restart), `queued`, `failed`, `filed` (a finished brief that ran no Run) or
    /// `already_implemented` (settled because its change was already on its branch).
    pub kind: String,
    /// Why it waits, why its last start failed, or why it failed.
    pub reason: Option<String>,
    /// Start tries that failed in a row.
    pub failures: u32,
    /// When the next try is due, as Unix seconds, while it waits out a backoff.
    pub retry_at: Option<f64>,
    /// The Agent assigned, when there is one.
    pub agent: Option<String>,
    /// The Station that holds it; absent for a brief no Station has taken.
    pub station: Option<String>,
    /// What to show beside its handle: the brief's name.
    pub name: Option<String>,
    /// When the Registry last said so, as Unix seconds.
    pub at: Option<f64>,
    /// Whether it failed placement: no Agent could take its brief, so it never became a Mission.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[map(default)]
    pub placement: bool,
}

/// The body a Station registers a Run with: whose Run it is, and the Mission's brief.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
pub struct RunRegistration {
    /// The Operation that owns the Mission.
    pub operation_id: String,
    /// The Mission.
    pub mission_id: String,
    /// The provider-issued Run ID.
    pub run_id: String,
    /// The Mission's brief and sanitized launch manifest, when the Station has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mission: Option<LaunchManifest>,
    /// The Station registering the Run, when it names itself: a Station holding the shared token
    /// has no identity of its own, and the gateway sends the Run's input to the Station named here.
    /// A certified Station is its certificate's and may name no other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<String>,
}

/// A deliverable is `kind` or `kind:target`.
impl guatiao::Schema for crate::directorates::m::deliverables::Deliverable {
    fn kind(alloc: guatiao::Alloc) -> guatiao::schema::KindBuilder {
        guatiao::schema::KindBuilder::string_in(alloc)
    }
}
