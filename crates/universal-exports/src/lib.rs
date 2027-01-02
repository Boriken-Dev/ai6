#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]
#![warn(missing_docs)]

mod access_admin;
mod account_names;
mod account_pins;
mod account_sign_in;
mod accounts;
mod agents;
mod answer;
mod api_error;
mod apply_diff;
mod attachments;
mod attention;
#[cfg(test)]
mod attention_tests;
mod board;
#[cfg(test)]
mod board_tests;
mod brief;
mod browser_link;
mod charges;
mod compartments;
mod config_secrets;

/// A record from a JSON value, for tests.
#[cfg(test)]
pub(crate) fn rec(value: serde_json::Value) -> ai6::StoredRecord {
    ai6::StoredRecord::from_serde(&value).unwrap()
}

mod controls;
mod cookies;
mod departed;
#[cfg(test)]
mod destination_tests;
mod direct;
mod documents;
#[cfg(test)]
mod documents_tests;
mod factor_seal;
mod finish_writes;
#[cfg(test)]
mod follow_up_tests;
mod forwarded;
mod gateway_config;
pub mod gateway_keys;
mod gateway_runs;
mod gateway_state;
mod green_ink;
#[cfg(all(test, feature = "cli"))]
mod ha_tests;
mod held;
mod identity;
mod inline_seal;
mod issues;
mod key_files;
mod keys;
pub mod liaison;
mod libraries;
#[cfg(all(test, feature = "cli"))]
mod libraries_tests;
mod link_key;
mod loadouts;
mod mcp_tools;
#[cfg(test)]
mod mcp_tools_tests;
mod mission_actions;
mod models;
mod naming;
mod negotiate;
mod node_grants;
mod node_repair;
pub use browser_link::BrowserWebTransport;
pub use node_grants::{
    BohioKeyRequest, BohioKeysView, HostGrantMade, HostGrantRequest, HostGrantsView,
};
pub use policy::{GatewayPolicy, GatewaySubject};
pub use station_link::StationWebTransport;
mod hash_bound;
mod moneypenny;
mod node_link;
#[cfg(test)]
#[path = "../../ai6/tests/older_links/mod.rs"]
mod older_links;
mod oo_preferences;
#[cfg(test)]
mod oo_preferences_tests;
mod orders;
mod page_access;
mod passkey_store;
#[cfg(test)]
mod passkey_tests;
mod policy;
mod pools;
mod principals;
#[cfg(test)]
mod principals_tests;
#[cfg(test)]
mod profile_tests;
mod proposals;
mod providers;
mod purge;
#[cfg(test)]
mod purge_tests;
mod quarantines;
mod queued;
#[cfg(all(test, feature = "cli"))]
mod record_seal_tests;
mod refused;
pub mod relay;
#[cfg(test)]
mod rename_tests;
mod reports;
mod reviews;
mod roster;
mod routes;
mod run_attach;
#[cfg(test)]
mod run_attach_tests;
mod run_share;
mod search;
#[cfg(test)]
mod search_tests;
mod second_factor;
#[cfg(all(test, feature = "cli"))]
mod secret_prompt_relay_tests;
mod secret_prompts;
#[cfg(all(test, feature = "cli"))]
mod secret_prompts_tests;
mod secrets;
mod sessions;
mod sign_in;
mod sleepers;
#[cfg(test)]
mod sleepers_tests;
mod source_facts;
#[cfg(test)]
mod source_facts_tests;
mod source_follow_up;
#[cfg(test)]
mod source_follow_up_tests;
mod source_reads;
#[cfg(test)]
mod source_reads_tests;
mod station_auth;
mod station_forget;
mod station_link;
#[cfg(all(test, unix))]
mod station_link_e2e_tests;
#[cfg(test)]
mod station_link_tests;
mod station_runs;
mod station_stop;
mod stations_pairing;
#[cfg(test)]
mod stations_pairing_tests;
mod sweep;
mod tasks;
#[cfg(test)]
mod test_programs;
#[cfg(test)]
mod test_support;
mod throttle;
mod timeline;
mod tls;
mod totp_store;
mod transcripts;
mod tree;
mod trials;
mod unstarted;
#[cfg(test)]
mod unstarted_tests;
mod user_admin;
mod validation;
mod verdicts;
mod vocabularies;
mod waiting;
#[cfg(test)]
mod written_state_tests;

use ai6::TimelineDetailKey;
use ai6::wire::login::{IssuedAccessToken, LoginRequest};
use ai6::wire::missions::{
    CreateMission, MissionCreated, NewMissionIssue, RenameMission, RenamedMission,
};
use coqui_access_kit::flow::Marks;
use coqui_access_kit::secret;
use core::future::Future;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ai6::directorates::m::access::SignInContext;
use ai6::directorates::registry::backend::*;
use ai6::directorates::registry::mission_issues::{IssueLink, LinkRelation, LinkState};
use ai6::{
    AccessTokenRecord, AgentRole, Attempt, AuditRecord, Authenticator, AuthorizationRequest,
    Authorizer, Brief, ConfigProvider, Directory, Lookup, MissionHandle, MissionProposal,
    MissionUsage, Origin, Person, Provenance, Quarantine, SignInFactor, StationSettings, TimeLimit,
    TimelineEvent, Verdict,
};

/// How a brief's provenance names the gateway as the place it was accepted.
const GATEWAY_RECEIVER: &str = "universal-exports";

/// The mail post of the terminal input for a Run, followed by the Station that holds it (nothing,
/// for a Run no Station is known to hold).
const INPUT_POST: &str = "station:";

/// The kind of mail a person's terminal input is: what the Station's input taker asks the post for,
/// leaving every other kind in a Station's post for the takers that read it.
const INPUT_KIND: &str = "agent_input";

use ai6_diptel::{
    FrameReceiver, IncomingFrame, LifecycleEvent, MissionId, OperationId, RunId, RunState,
    TerminalData, TerminalDirection, TerminalResize, lifecycle_frames, resize_frames,
    terminal_frames,
};
use axum::Extension;
use axum::body::{Body, Bytes};
use axum::extract::ws::{CloseFrame, Message, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::header::{AUTHORIZATION, COOKIE, ORIGIN, RETRY_AFTER, SET_COOKIE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use coqui_access_passkey::Passkeys;
use coqui_access_signin::Refusal;
use coqui_peer::PeerId;
use futures_util::{SinkExt, StreamExt};
use guatiao::{Map, TryAsRef};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, broadcast};
use tree::{OperationTree, operation_request, resource_request};
use uuid::Uuid;

pub use access_admin::{EitherAuthorizer, LiveAccess};
pub use agents::{AgentRoute, AgentView, RetirementNotice};
use controls::ControlBook;
pub use controls::ControlStatus;
pub use factor_seal::{FactorSealer, SealError};
pub use forwarded::{ProxySecret, TrustedProxies};
pub use hash_bound::Checks;
pub use held::{HeldBriefDecision, HeldBriefEntry, HeldBriefSummary};
pub use issues::{EntryView, IssueView, IssueWrite, MissionIssues, QuestionView, ReplyCounts};
pub use key_files::KeyFiles;
pub use keys::KeyProvider;
pub use link_key::{identity_from_text, identity_text};
pub use moneypenny::{AssistantConfig, PagesConfig, PagesKey, ViewLimits};
pub use negotiate::{ChannelBinding, NEGOTIATE as NEGOTIATE_PROVIDER, tls_server_end_point};
pub use pools::{
    BoardAccount, BoardClaim, BoardLogin, BoardLoginRequest, BoardUsageRead, BoardWindow, PoolBoard,
};
pub use throttle::LoginLimits;
pub use throttle::retired_keys_notice as retired_login_keys_notice;
use throttle::{Scope, SignInThrottle};
/// What is known of a Source instance, from its Operation ID, its name, its provider ID and its
/// settings; `None` when nothing is, and the gateway falls back to the instance's own `labels`.
pub type SourceFactsFn =
    Arc<dyn Fn(&str, &str, &str, &ai6::ChosenSettings) -> Option<ai6::SourceFacts> + Send + Sync>;
pub use source_facts::published_source_facts;

pub use ai6::wire::{
    BoardDisposition, BoardMission, BoardOperation, BoardPending, BoardQueueEntry, BoardRun,
    BoardStation, BoardTheater, LaunchManifest, MissionRun, StationBoard,
};
pub use inline_seal::{SealedCredential, SweepReport};
pub use roster::{
    EffectiveBound, EffectiveCeiling, EffectiveOperation, RosterChange, RosterRecord, RosterRecords,
};
pub use second_factor::passkey::{PASSKEY as PASSKEY_PROVIDER, passkey_provider};
pub use second_factor::{TOTP as TOTP_PROVIDER, totp_builder, totp_provider};
pub use sign_in::{LiveSignIn, SignInLoader, nothing_offered};
use station_auth::StationCaller;
pub use station_auth::{DEFAULT_REPLAY_ENTRIES, SharedStationToken};
pub use timeline::{TimelineGap, TimelineGapStatus, TimelineItem, TimelinePage};
pub use tls::tls_server_config;

use self::api_error::*;
pub use self::attachments::*;
pub(crate) use self::board::*;
pub(crate) use self::cookies::*;
pub use self::gateway_config::*;
pub(crate) use self::identity::*;
pub(crate) use self::mission_actions::*;
pub use self::proposals::*;
pub(crate) use self::sessions::*;
pub(crate) use self::station_runs::*;
use self::user_admin::*;
use self::validation::*;

/// Bytes a frame's length field can grow by past an empty frame's.
const LENGTH_GROWTH: usize = 10;

/// The header in which the trusted reverse proxy proves it sent a request that asserts an
/// identity: anything that reaches the gateway's port directly can set the identity header too.
pub const PROXY_SECRET_HEADER: &str = "x-ai6-proxy-secret";

/// Failures returned by gateway policy and bounded-state operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GatewayError {
    /// A required setting is absent or outside its accepted bound.
    InvalidConfiguration,
    /// The Registry relay has no key or its key differs from the Registry's.
    RelayUnavailable,
    /// The caller did not authenticate as a Station.
    Unauthorized,
    /// A grant does not match the registered Station, Mission or Run.
    Forbidden,
    /// A requested Mission or Run has not been registered.
    NotFound,
    /// A viewer, writer or prior event already occupies this bounded slot.
    Conflict,
    /// A frame or history event exceeded a configured bound.
    TooLarge,
    /// Guatiao rejected a malformed or schema-invalid frame.
    InvalidFrame,
    /// The one bounded queue for agent input has no capacity.
    Backpressure,
    /// An attachment credential is unknown, expired or already consumed.
    InvalidCredential,
    /// No Station is known to hold the Run, so nothing could take what is typed into it.
    NoStation,
    /// The Station that holds the Run is away: not linked to any gateway that is up, and not
    /// checked in lately.
    StationAway,
}

impl fmt::Display for GatewayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidConfiguration => "gateway configuration is invalid",
            Self::RelayUnavailable => "gateway relay is unavailable",
            Self::Unauthorized => "Station authentication is required",
            Self::Forbidden => "the grant does not authorize this Station and Run",
            Self::NotFound => "the Station or Run was not found",
            Self::Conflict => "a bounded gateway resource is already occupied",
            Self::TooLarge => "the frame exceeds the configured bound",
            Self::InvalidFrame => "the guatiao frame is invalid",
            Self::Backpressure => "the bounded input queue is full",
            Self::InvalidCredential => "the attachment credential is invalid or expired",
            Self::NoStation => "no Station holds this Run",
            Self::StationAway => "Station away",
        };
        f.write_str(message)
    }
}

impl std::error::Error for GatewayError {}

/// Gateway state shared by the HTTP handler and the Station channel.
#[derive(Clone)]
pub struct Gateway {
    config: std::sync::Arc<GatewayConfig>,
    inner: std::sync::Arc<Mutex<Inner>>,
    registry: Option<Arc<dyn RegistryBackend>>,
    /// How a Station proves itself on `/v1/station/*` (see [`station_auth`]).
    station_auth: std::sync::Arc<station_auth::StationAuth>,
    /// The gateway's policy layers: the system file beside `unex.cfg` and what its settings were last judged to be.
    policy: Arc<policy::GatewayPolicy>,
    /// The key that signs the secret requests this gateway leaves for the Stations, and how long
    /// each stays valid in seconds.
    secret_requester: Option<(ai6::directorates::q::sealing::Signer, f64)>,
    /// The roots this gateway verifies scope-key records, Station certificates and answers against.
    secret_trust: ai6::directorates::q::sealing::Trust,
    /// The serials of the device certificates this gateway signs.
    device_nonces: Arc<secret_prompts::DeviceNonces>,
    access: Option<AccessProviders>,
    roster: Option<Arc<dyn ConfigProvider>>,
    source_facts: Option<SourceFactsFn>,
    access_admin: Option<Arc<access_admin::LiveAccess>>,
    compartment_reads: compartments::AuditMemory,
    accounts: Option<Arc<dyn ai6::Accounts>>,
    login_guard: std::sync::Arc<std::sync::RwLock<std::sync::Arc<SignInThrottle>>>,
    /// The bound on password checks, one for the process; it outlives a change of the record.
    hashing: Arc<hash_bound::HashBound>,
    /// Refused resumes, apart from `login_guard` so they cost nobody a try at their password.
    resume_guard: std::sync::Arc<std::sync::RwLock<std::sync::Arc<SignInThrottle>>>,
    /// Refused tickets, apart from `login_guard`: a computer sends its ticket by itself, so those
    /// of one office cost nobody there a code or a passkey.
    ticket_guard: std::sync::Arc<std::sync::RwLock<std::sync::Arc<SignInThrottle>>>,
    /// The tries at an attach token, a ticket or a socket, by address, whatever they name.
    attach_guard: Arc<std::sync::Mutex<AttachGuard>>,
    controls: Arc<std::sync::Mutex<ControlBook>>,
    control_ready: Arc<tokio::sync::Notify>,
    assistant: Option<Arc<moneypenny::Assistant>>,
    job_poll_max_wait: Duration,
    pages: Option<Arc<moneypenny::pages::PageStore>>,
    pages_config: Option<PagesConfig>,
    /// The person each live [`StandIn`] reads as, by the SHA-256 of its bearer.
    stand_ins: Arc<std::sync::Mutex<HashMap<String, String>>>,
    /// Whether this gateway is a first start (on loopback, no Station token or key of its own
    /// named): only then does `POST /v1/station/first-start-access-tokens` answer.
    first_start_sign_in: bool,
    /// Live tracker reads waiting for the Headquarters Station.
    source_reads: Arc<source_reads::SourceReads>,
    /// Requests for an MCP server's tools waiting for a Station.
    mcp_tools: Arc<mcp_tools::McpTools>,
    /// People's requests for a Station's host that wait for Headquarters's answer.
    host_acts: Arc<node_repair::HostActs>,
    /// Peer-pairing requests queued for a Station, and callers waiting for answers.
    pairing: Arc<stations_pairing::StationPairing>,
    /// The people attached to Runs, and what waits for their Stations.
    attach: Arc<run_attach::Relay>,
    /// The images people send Moneypenny, kept beside the pages.
    images: Option<Arc<moneypenny::images::ImageStore>>,
    /// The peers Liaison serves A2A to, on links and on `/v1/a2a`.
    liaison: Option<Arc<liaison::LiaisonConfig>>,
    /// The key, codes and live connections of the links to people's own agents; without it
    /// those routes answer 503.
    agent_links: Option<Arc<moneypenny::links::Links>>,
    browser_links: Option<Arc<browser_link::BrowserLinks>>,
    /// The keys Stations enrolled for their links, and the links up.
    station_links: Arc<station_link::StationLinks>,
    /// The links of Stations' nodes, and the streams joined to them.
    node_links: Arc<node_link::NodeLinks>,
    /// The loop that asks who holds `station.host` on which Station, for the nodes.
    host_checks: Arc<node_grants::HostChecks>,
    /// How many times [`Gateway::router`] has built a router for this gateway, for the test that
    /// holds a tool call to none.
    #[cfg(test)]
    router_builds: Arc<std::sync::atomic::AtomicUsize>,
    /// The providers this gateway process has loaded, reported beside each Station's.
    own_providers: Arc<Vec<ai6::providers::ProviderEntry>>,
    /// What keeps this gateway from being whole while it serves: the stored records it left out
    /// because they cannot be read, and the parts of its settings file it refused.
    degraded: Arc<Vec<ai6::Degradation>>,
    /// What was last written for each person seen signing in.
    sightings: Arc<principals::Sightings>,
    /// The flow that keeps sign-ins waiting for their next step, rebuilt when its limits change.
    waits: Arc<waiting::Waits>,
    /// What the gateways sharing the Registry send each other through it; none without a Registry.
    relay: Option<Arc<relay::Relay>>,
    /// Where each Station's link is up, as the other gateways noted it.
    station_notes: Option<relay::Mirror<station_link::LinkUp>>,
    /// Tells this gateway's connections that a sign-in to an account moved on.
    account_sign_ins: Arc<account_sign_in::Moved>,
    /// What this gateway last read of the Stations' check-ins.
    check_ins: Arc<std::sync::Mutex<station_link::CheckIns>>,
    /// What the gateways sharing the Registry know of each other's Runs; none without a Registry.
    shared: Option<Arc<run_share::RunShare>>,
}

impl fmt::Debug for Gateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gateway")
            .field("config", &self.config)
            .field("state", &"[REDACTED]")
            .finish()
    }
}

/// The cookie that resumes a sign-in; only `resume` and `logout` read it.
const SESSION_COOKIE: &str = "__Secure-ai6_session";

#[cfg(test)]
mod tests {
    pub(crate) use super::test_support::*;
}
