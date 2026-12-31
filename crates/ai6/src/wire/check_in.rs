// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The check-in keys whose values use AI6's own types.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::OpaqueJson;
use crate::{OnRetire, ResourceLimits, Resources, Retirement, TheaterSummary};
use ai6_diptel::station::SettingsNotice;

use crate::directorates::q::mcp_listing::OverlayReport;
use crate::directorates::section_00::agent::StartOptions;
use crate::providers::{FoundLibrary, ProviderEntry};
use crate::{AgentRole, ConfigStatus, Degradation, OperationPolicy, RouteRef, StationReport};

use super::BoardQueueEntry;

/// An Agent's effective and configured clearance in an Operation, with its aliases.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentClearance {
    /// The level the Agent works at.
    pub clearance: Option<String>,
    /// The level its roster sets.
    pub configured: Option<String>,
    /// Its other names in this Operation.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Whether its grant could not be read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unreadable: bool,
}

/// A Mission that failed before any harness started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedStart {
    /// The Mission's ID.
    pub mission_id: String,
    /// The Operation that owns the Mission.
    pub operation_id: String,
    /// The Agent assigned when it failed.
    pub agent: Option<String>,
    /// Why it failed.
    pub reason: Option<String>,
}

/// What one account or route may use, as its handler said: a model look's report.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelFound {
    /// `pool/account`, or `agent/handler/model` for a route that draws from no pool.
    pub source: String,
    /// The pool, for an account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    /// The account, for an account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The Agent, for a route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The route, for a route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<RouteRef>,
    /// The handler asked.
    pub handler: String,
    /// Tokens one request to the route may hold, when the route has a cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_cap: Option<u64>,
    /// What it said.
    pub options: StartOptions,
    /// When, as Unix seconds.
    pub at: f64,
}

/// An Agent's upcoming or effective retirement as reported at check-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRetirement {
    /// The Agent's codename.
    pub agent: String,
    /// The retirement date.
    pub retire_on: String,
    /// The work policy from that date.
    pub on_retire: OnRetire,
    /// Whether the date is approaching or has arrived.
    pub status: Retirement,
}

/// The count of live Runs and those making progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunLiveness {
    /// Live Runs.
    pub running: usize,
    /// Live Runs that sent progress within the threshold.
    pub progressing: usize,
}

/// The Station's last report of its control loop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlLiveness {
    /// Controls finished.
    pub processed: u64,
    /// Controls rejected after timing out.
    pub failed_back: u64,
    /// The last heartbeat, as Unix seconds.
    pub heartbeat: f64,
}

/// When the Station's last charge turn finished.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChargeLiveness {
    /// The charge's scope.
    pub scope: String,
    /// When its last turn finished, as Unix seconds.
    pub last_turn_ended: Option<f64>,
    /// Seconds since it finished.
    pub age_secs: Option<f64>,
}

/// Whether a charge that must exist is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoverageState {
    /// This Station runs the charge, or is about to.
    Held,
    /// Another Station holds the charge's lease.
    HeldElsewhere,
    /// No record keeps it: no `station:<id>` and no `station:*`, or no `m`.
    Missing,
    /// A record keeps it, but its Agent has no handler this Station can start.
    Unstartable,
}

/// How a charge every Station and M must have stands on the Station that reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChargeCoverage {
    /// The charge's scope: `m` (on the Headquarters Station) or `station:<id>` (its own).
    pub scope: String,
    /// Whether it is kept.
    pub state: CoverageState,
    /// Why it is not, for `missing` and `unstartable`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// The Agent the record names, for `unstartable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The handlers that Agent needs and this Station lacks, for `unstartable`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lacks: Vec<String>,
}

/// The step of a poll that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PollStep {
    /// The provider could not be built from its settings.
    Build,
    /// The stored cursor could not be read.
    Cursor,
    /// The provider's poll failed.
    Fetch,
    /// An item could not be taken by the Registry.
    Deliver,
    /// The new cursor could not be stored.
    CursorStore,
}

impl PollStep {
    /// The step's name in health and in degradation text.
    pub fn name(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Cursor => "cursor",
            Self::Fetch => "fetch",
            Self::Deliver => "deliver",
            Self::CursorStore => "cursor-store",
        }
    }
}

/// How a poll failed: the step and what it said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollFailure {
    /// The step that failed.
    pub step: PollStep,
    /// The error it reported.
    pub error: String,
}

impl PollFailure {
    #[cfg(feature = "daemon")]
    pub(crate) fn at(step: PollStep, error: impl std::fmt::Display) -> Self {
        Self {
            step,
            error: error.to_string(),
        }
    }

    /// This failure with its error on one line of at most `bytes` (`[sources] error_bytes`), so a
    /// provider that echoes a whole response cannot fill the check-in, and with no user name or
    /// password in the addresses it names.
    #[cfg(feature = "daemon")]
    pub(crate) fn within(mut self, bytes: crate::bounds::Limit) -> Self {
        let error = crate::directorates::m::repository::redact(&self.error);
        self.error = crate::bounds::one_line_cut(&error, bytes);
        self
    }
}

impl std::fmt::Display for PollFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} failed: {}", self.step.name(), self.error)
    }
}

/// A Source's current polling state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourcePollState {
    /// No poll has run.
    NeverRan,
    /// The last poll failed.
    Failed,
    /// A poll is underway.
    Running,
    /// The last poll succeeded.
    Ok,
}

impl SourcePollState {
    /// The state's word on the wire.
    pub fn name(self) -> &'static str {
        match self {
            Self::NeverRan => "never_ran",
            Self::Failed => "failed",
            Self::Running => "running",
            Self::Ok => "ok",
        }
    }
}

/// A Station certificate that is to be renewed, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificateDue {
    /// The serial of the certificate the Station has.
    pub serial: u64,
    /// Why it is to be renewed, in a sentence; a time in it reads `N (Unix seconds)`.
    pub why: String,
}

/// What a Station reports of its Bohío node when it serves the node itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeReport {
    /// How the node is hosted: `in-process`, in the Station's own process, so it does not outlive
    /// the Station.
    pub hosting: String,
}

/// The Station's polling and cursor report for a Source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourcePollLiveness {
    /// The Operation and Source instance.
    pub source: String,
    /// The interval between polls in seconds.
    pub every: f64,
    /// When the last poll returned, as Unix seconds, whether it succeeded or failed.
    pub last_completed: Option<f64>,
    /// When the last poll began, as Unix seconds; the poll in flight when the state is `running`.
    #[serde(default)]
    pub last_started: Option<f64>,
    /// When a poll last succeeded, as Unix seconds; `None` when none has.
    #[serde(default)]
    pub last_ok: Option<f64>,
    /// When the Source is next polled, as Unix seconds, while its tracker's rate limit holds it
    /// back past its normal interval; `None` when nothing does.
    #[serde(default)]
    pub deferred_until: Option<f64>,
    /// The current polling state.
    pub state: SourcePollState,
    /// The latest poll failure, when there was one.
    pub failed: Option<PollFailure>,
    /// When the cursor was last updated, as Unix seconds.
    pub cursor_updated: Option<f64>,
    /// Seconds since the cursor was last updated.
    pub cursor_age_secs: Option<f64>,
}

/// The flattened JSON fields at the Station persistence boundary.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct CheckInFields(BTreeMap<String, OpaqueJson>);

/// Known fields whose old representation differs from the typed encoding. An absent field
/// stays absent, and a malformed or partially readable field keeps its original encoding.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct CheckInWireOverrides(BTreeMap<String, Option<OpaqueJson>>);

impl CheckInFields {
    pub(crate) fn encode(
        check_in: &CheckIn,
        overrides: &CheckInWireOverrides,
    ) -> serde_json::Result<Self> {
        let mut fields: Self = serde_json::from_value(serde_json::to_value(check_in)?)?;
        for (key, original) in &overrides.0 {
            if let Some(value) = original {
                fields.0.insert(key.clone(), value.clone());
            } else {
                fields.0.remove(key);
            }
        }
        // Identity and time belong to the Registry, never to the check-in payload.
        fields.0.remove("station");
        fields.0.remove("seen");
        Ok(fields)
    }

    pub(crate) fn into_record(self) -> serde_json::Result<(CheckIn, CheckInWireOverrides)> {
        let check_in = CheckIn::read_fields(&self)?;
        let mut canonical = Self::encode(&check_in, &CheckInWireOverrides::default())?;
        let mut overrides = BTreeMap::new();
        for (key, original) in self.0 {
            // Object equality ignores member order, which a stored row's bytes preserve.
            if let Some(current) = canonical.0.remove(&key)
                && serde_json::to_vec(&current)? == serde_json::to_vec(&original)?
            {
                continue;
            }
            overrides.insert(key, Some(original));
        }
        overrides.extend(canonical.0.into_keys().map(|key| (key, None)));
        Ok((check_in, CheckInWireOverrides(overrides)))
    }
}

macro_rules! check_in_key {
    ($field:ident) => {
        stringify!($field)
    };
    ($field:ident, $key:literal) => {
        $key
    };
}

macro_rules! check_in {
    ($(
        $(#[$meta:meta])*
        $field:ident $(as $key:literal)?: $ty:ty => $reader:ident
    ),+ $(,)?) => {
        /// A Station's shared check-in, including the keys that carry AI6 records.
        #[derive(Debug, Clone, Default, PartialEq, Serialize)]
        pub struct CheckIn {
            /// The protocol-only keys, which also build without AI6.
            #[serde(flatten)]
            pub common: ai6_diptel::station::CheckIn,
            $(
                $(#[$meta])*
                $(#[serde(rename = $key)])?
                pub $field: $ty,
            )+
            /// Unrecognized peer fields carried through the Registry.
            #[serde(flatten)]
            pub(crate) extras: BTreeMap<String, OpaqueJson>,
        }

        impl CheckIn {
            fn read_fields(fields: &CheckInFields) -> serde_json::Result<Self> {
                let common = ai6_diptel::station::CheckIn::deserialize(
                    serde::de::value::MapDeserializer::new(
                        fields.0.iter().map(|(key, value)| (key.as_str(), value.as_deserializer())),
                    ),
                )?;
                let extras = fields.0.iter()
                    .filter(|(key, _)| {
                        !ai6_diptel::station::CheckIn::KEYS.contains(&key.as_str())
                            && !matches!(key.as_str(), $(check_in_key!($field $(, $key)?))|+ | "station" | "seen")
                    })
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
                Ok(Self {
                    common,
                    $($field: $reader(fields.0.get(check_in_key!($field $(, $key)?))),)+
                    extras,
                })
            }
        }
    };
}

impl<'de> Deserialize<'de> for CheckIn {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = CheckInFields::deserialize(deserializer)?;
        Self::read_fields(&fields).map_err(serde::de::Error::custom)
    }
}

check_in! {
    /// The global role catalog, absent when it exceeded the check-in budget.
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_roles: Option<Vec<AgentRole>> => list,
    /// Each posted Agent's clearance by Operation and codename.
    agent_clearances: BTreeMap<String, BTreeMap<String, AgentClearance>> => field,
    /// What each account and route may start with, as its handler said.
    models: Vec<ModelFound> => entries,
    /// Overlays the Station last reported, absent if it did not report them.
    #[serde(skip_serializing_if = "Option::is_none")]
    overlays: Option<Vec<OverlayReport>> => list,
    /// Providers loaded by the Station, with their configuration schemas and forms.
    providers: Vec<ProviderEntry> => field,
    /// Libraries the Station found and left unloaded.
    found_libraries: Vec<FoundLibrary> => field,
    /// Missions waiting to start or resume.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    queue: Vec<BoardQueueEntry> => entries,
    /// Missions that failed before their first Run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    failed_starts: Vec<FailedStart> => entries,
    /// The Station's configuration status.
    #[serde(skip_serializing_if = "Option::is_none")]
    config: Option<ConfigStatus> => field,
    /// The latest report filed in the Station's logbook.
    #[serde(skip_serializing_if = "Option::is_none")]
    head_of_station: Option<StationReport> => field,
    /// What keeps the Station from being whole.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    degraded: Vec<Degradation> => field,
    /// The placement and operating policies, absent when they exceeded the check-in budget.
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_policies: Option<BTreeMap<String, OperationPolicy>> => policies,
    /// Theaters available to the Station, absent on older check-ins.
    #[serde(skip_serializing_if = "Option::is_none")]
    theaters: Option<Vec<TheaterSummary>> => field,
    /// The host's resource sample.
    #[serde(skip_serializing_if = "Option::is_none")]
    resources: Option<Resources> => field,
    /// The Station's resource thresholds.
    #[serde(skip_serializing_if = "Option::is_none")]
    resource_limits: Option<ResourceLimits> => field,
    /// Registry keys it gave back, and their exclusion expiry in Unix seconds.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    declined: BTreeMap<String, f64> => field,
    /// Missions waiting for a person with no harness running.
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting_missions: Option<BTreeSet<String>> => set,
    /// Agents nearing or at retirement.
    #[serde(skip_serializing_if = "Option::is_none")]
    retirements: Option<Vec<AgentRetirement>> => list,
    /// Run counts under the historical check-in key.
    #[serde(skip_serializing_if = "Option::is_none")]
    run_liveness as "sessions": Option<RunLiveness> => field,
    /// Source poll and cursor reports.
    #[serde(skip_serializing_if = "Option::is_none")]
    source_polls: Option<Vec<SourcePollLiveness>> => field,
    /// The control loop's last heartbeat and counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    controls: Option<ControlLiveness> => field,
    /// The age of each charge's last turn.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    charges: Vec<ChargeLiveness> => field,
    /// How the charges every Station and M must have stand here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    charge_coverage: Vec<ChargeCoverage> => entries,
    /// Missions whose states outlived their Runs.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    orphaned: BTreeSet<String> => string_set,
    /// Source intake settings that differ from their defaults.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    intake_non_default: Vec<SettingsNotice> => field,
    /// The Bohío node, when the Station serves it itself: it stops with the Station.
    #[serde(skip_serializing_if = "Option::is_none")]
    node: Option<NodeReport> => field,
    /// Its certificate is to be renewed, and M's key may do it.
    #[serde(skip_serializing_if = "Option::is_none")]
    certificate_due: Option<CertificateDue> => field,
    /// The build of AI6 the Station runs, as `git describe` named its checkout.
    #[serde(skip_serializing_if = "Option::is_none")]
    build: Option<String> => field,

}

impl CheckIn {
    /// Read the named Operation's policy independently of other Operations' policies.
    pub fn operation_policy(&self, operation: &str) -> Option<&OperationPolicy> {
        self.operation_policies.as_ref()?.get(operation)
    }

    /// Returns fields whose keys this version of AI6 does not recognize.
    pub fn extras(&self) -> &BTreeMap<String, OpaqueJson> {
        &self.extras
    }
}

fn field<T: DeserializeOwned + Default>(value: Option<&OpaqueJson>) -> T {
    value.and_then(OpaqueJson::read).unwrap_or_default()
}

fn list<T: DeserializeOwned>(value: Option<&OpaqueJson>) -> Option<Vec<T>> {
    Some(
        value?
            .read::<Vec<OpaqueJson>>()?
            .into_iter()
            .filter_map(|entry| entry.decode().ok())
            .collect(),
    )
}

fn entries<T: DeserializeOwned>(value: Option<&OpaqueJson>) -> Vec<T> {
    list(value).unwrap_or_default()
}

fn set(value: Option<&OpaqueJson>) -> Option<BTreeSet<String>> {
    Some(list(value)?.into_iter().collect())
}

fn string_set(value: Option<&OpaqueJson>) -> BTreeSet<String> {
    set(value).unwrap_or_default()
}

fn policies(value: Option<&OpaqueJson>) -> Option<BTreeMap<String, OperationPolicy>> {
    Some(
        value?
            .read::<BTreeMap<String, OpaqueJson>>()?
            .into_iter()
            .filter_map(|(operation, policy)| Some((operation, policy.decode().ok()?)))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "daemon")]
    fn a_poll_failure_keeps_a_bounded_error_cut_on_a_character_boundary() {
        let bound = crate::bounds::Limit::at(100);
        let short = PollFailure::at(PollStep::Fetch, "short").within(bound);
        assert_eq!(short.error, "short");
        // Three bytes each, so the cut falls inside one unless it moves back.
        for text in ["€".repeat(2_000), format!("x{}", "€".repeat(2_000))] {
            let failure = PollFailure::at(PollStep::Fetch, &text).within(bound);
            assert!(failure.error.len() <= 100, "{}", failure.error.len());
            assert!(failure.error.ends_with('…'));
            assert!(text.starts_with(failure.error.trim_end_matches('…')));
        }
        let exact = "a".repeat(100);
        let kept = PollFailure::at(PollStep::Fetch, &exact).within(bound);
        assert_eq!(kept.error, exact);
    }

    #[test]
    #[cfg(feature = "daemon")]
    fn a_poll_failure_keeps_no_credential_of_an_address_it_names() {
        let said = "GET https://ana:hunter2@tracker.example/api: timed out";
        let kept = PollFailure::at(PollStep::Fetch, said).within(crate::bounds::Limit::at(100));
        assert_eq!(kept.error, "GET https://tracker.example/api: timed out");
    }

    #[test]
    fn a_check_in_keeps_the_wire_older_peers_read() {
        let legacy: CheckInFields = serde_json::from_str(
            r#"{
                "host": "h", "roles": ["execution"], "capacity": 2, "running": 1,
                "labels": {}, "operations": ["G"], "runnable_operations": ["G"],
                "operation_names": {},
                "agent_roles": [{"id": "case", "purpose": "work", "policy": "report"}],
                "agent_clearances": {"G": {
                    "007": {"clearance": "desk", "configured": "field", "aliases": ["Bond"], "unreadable": true},
                    "008": {"clearance": "field", "configured": "field", "aliases": []}
                }},
                "models": [{"source": "team/a", "pool": "team", "account": "a", "handler": "codex", "at": 2.0,
                    "options": {
                        "models": {"state": "known", "value": [{"id": "m", "name": null, "description": null, "efforts": ["low"]}]},
                        "efforts": {"state": "unknown", "reason": "not said"},
                        "modes": {"state": "not_supported"},
                        "config": {"state": "not_supported"},
                        "sessions": {"state": "not_supported"}
                    }}],
                "overlays": [{"name": "tools", "digest": "sha256:tree", "skills": ["check"],
                              "has_bin": true, "has_python": false, "at": 3.0}],
                "providers": [{"id": "pipe", "name": "Pipe", "version": "1", "kinds": ["terminal"],
                                "schema": {"type": "object"}, "digest": "sha256:schema"}],
                "found_libraries": [{"file": "sample.so", "digest": "sha256:library", "kinds": [],
                                     "verdict": "unpinned", "signed": false}],
                "queue": [{"mission_id": "queued", "operation_id": "G", "agent": null, "state": "queued",
                           "failures": 1, "retry_in_secs": 5.0, "needs_person": false, "waiting": null}],
                "failed_starts": [{"mission_id": "failed", "operation_id": "G", "agent": "007", "reason": "start failed"}],
                "config": {"revision": "9007199254740993", "needs_restart": ["theater"]},
                "head_of_station": {"station": "s", "at": 4, "summary": "ready", "findings": []},
                "degraded": [{"kind": "source-poll", "subject": "work", "reason": "unreachable"}],
                "operation_policies": {"G": {
                    "operation": "G", "station_labels": {}, "stations": [], "theater": null,
                    "checkout": false, "agents": [], "placement": "spread",
                    "scorecard": {"window_days": 3, "small_sample": 2},
                    "retention": {"settled_missions": null, "max_per_pass": 7}
                }}
            }"#,
        )
        .unwrap();
        let check_in = CheckIn::read_fields(&legacy).unwrap();
        assert_eq!(
            CheckInFields::encode(&check_in, &Default::default())
                .unwrap()
                .0,
            legacy.0
        );

        let empty = serde_json::to_value(CheckIn::default()).unwrap();
        let empty = empty.as_object().unwrap();
        for key in ["agent_clearances", "models", "providers", "found_libraries"] {
            assert!(
                empty.contains_key(key),
                "{key} is published even when empty"
            );
        }
        for key in [
            "agent_roles",
            "overlays",
            "queue",
            "failed_starts",
            "config",
            "head_of_station",
            "degraded",
            "operation_policies",
        ] {
            assert!(
                !empty.contains_key(key),
                "{key} is absent when there is nothing to publish"
            );
        }
    }

    #[test]
    fn a_malformed_queue_row_leaves_the_other_rows_and_keys_readable() {
        let check_in: CheckIn = serde_json::from_str(
            r#"{"queue":[{"mission_id":42},{"mission_id":"m","operation_id":"G","state":"queued"}],
                "config":{"revision":"12"}}"#,
        )
        .unwrap();
        assert_eq!(check_in.queue.len(), 1);
        assert_eq!(check_in.queue[0].mission_id, "m");
        assert_eq!(check_in.config.unwrap().revision.as_deref(), Some("12"));
    }
}
