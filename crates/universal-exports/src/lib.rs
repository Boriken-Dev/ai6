#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]
#![warn(missing_docs)]

mod access_admin;
mod account_pins;
mod accounts;
mod agents;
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
mod departed;
mod direct;
mod documents;
#[cfg(test)]
mod documents_tests;
mod factor_seal;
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
mod station_stop;
mod stations_pairing;
#[cfg(test)]
mod stations_pairing_tests;
mod sweep;
mod tasks;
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
mod verdicts;
mod waiting;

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

pub use self::attachments::*;
pub(crate) use self::board::*;
pub use self::gateway_config::*;
use self::gateway_runs::*;
use self::gateway_state::*;
pub(crate) use self::mission_actions::*;
pub use self::proposals::*;
use self::routes::*;
pub(crate) use self::sessions::*;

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

#[derive(Serialize)]
struct UserProfile {
    person_id: String,
    name: String,
    display_name: Option<String>,
    /// The two letters of the avatar, from the directory's given name and surname; absent
    /// when the directory gave neither, and the client derives them from the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    initials: Option<String>,
    groups: Vec<String>,
    expires_at: f64,
    operations: Vec<UserOperationAccess>,
    stations: Vec<UserStationAccess>,
    /// The actions the person holds on the roster (`config:roster`).
    roster: Vec<String>,
    /// For each configuration family the roster routes serve beyond the roster (`charges`), the
    /// actions the person holds on `config:<family>`; a family with none is absent.
    config: BTreeMap<String, Vec<String>>,
    /// The actions the person holds on the global access policy (`access.read`, `access.manage`),
    /// the accounts (`account.manage`), other people's memory (`assistant.memory.admin`) and the
    /// global memory (`memory.write`), and approving a provider library (`plugin.manage`).
    global_actions: Vec<String>,
    /// The actions the person holds on M's own Reports (`config:reports`): `station.read` and
    /// `station.configure`.
    reports: Vec<String>,
    /// Whether this gateway serves Moneypenny, whom Outer Office offers only when it does.
    moneypenny: bool,
}

#[derive(Serialize)]
struct UserOperationAccess {
    operation_id: String,
    /// What the Operation is called, when it has a name.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// The nearest Operation above it the person may read; omitted for a root or when every
    /// ancestor is hidden from them.
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<String>,
    actions: Vec<String>,
    /// The compartments that give the person something here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    compartments: Vec<String>,
}

#[derive(Serialize)]
struct UserStationAccess {
    station_id: String,
    actions: Vec<String>,
}

#[derive(Serialize)]
struct StationSettingsResponse {
    station_id: String,
    max_concurrent_missions: usize,
    min_free_memory_mb: u64,
    max_cpu_percent: u32,
    configured: bool,
    execution_enabled: bool,
}

/// A settings change; an absent resource limit keeps its current value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateStationSettings {
    max_concurrent_missions: usize,
    #[serde(default)]
    min_free_memory_mb: Option<u64>,
    #[serde(default)]
    max_cpu_percent: Option<u32>,
}

#[derive(Serialize)]
struct AgentRoleResponse {
    #[serde(flatten)]
    role: AgentRole,
    operation_override: bool,
}

/// The page cookie of a browser's sign-in that `issued` was issued in: it names the sign-in
/// (`sign_in`, the session cookie's record) when there is one, else the token itself, and lasts as
/// long as what it names may.
fn page_cookie_for(
    gateway: &Gateway,
    issued: &IssuedAccessToken,
    sign_in: Option<&str>,
) -> Option<HeaderValue> {
    let seconds = match sign_in {
        Some(_) => issued
            .ends_at
            .map_or(f64::MAX, |ends| ends - issued_now(issued)),
        None => issued.expires_in,
    };
    page_access::set_page_cookie(gateway, sign_in.unwrap_or(&issued.token_id), seconds)
}

/// A session cookie just stored: its record's ID and the header that hands it to the browser.
struct NewSessionCookie {
    sign_in: String,
    header: HeaderValue,
}

/// Whether a browser's sign-in gets a session cookie: with renewal off the sign-in ends with its
/// first token, and there is nothing to come back to.
fn session_cookies_on(table: &ai6::UnexGatewayLimits) -> bool {
    table.session_cookie && table.session_max.get() != Some(Duration::ZERO)
}

/// Moves a sign-in's session cookie on to `idle` seconds from `now`, and never past `ends`: the
/// cookie stands while the sign-in is used, and a failure to write that down is not the
/// request's.
async fn keep_cookie(
    registry: Arc<dyn RegistryBackend>,
    cookie: &str,
    now: f64,
    idle: Option<f64>,
    ends: f64,
) {
    let until = idle.map_or(ends, |idle| (now + idle).min(ends));
    let until = if until.is_finite() { until } else { f64::MAX };
    let cookie = cookie.to_owned();
    let _ = tokio::task::spawn_blocking(move || registry.extend_access_token(&cookie, until)).await;
}

/// Stores a sign-in's session cookie, which ends `session_max` after `issued_at` and never
/// later, and `idle` seconds after `issued_at` unless the sign-in is renewed.
async fn store_session_cookie(
    registry: Arc<dyn RegistryBackend>,
    person_id: &str,
    issued_at: f64,
    session_max: TimeLimit,
    idle: Option<f64>,
    factors: Vec<SignInFactor>,
) -> Result<NewSessionCookie, ApiError> {
    let lifetime = session_max.as_secs_f64();
    // No bound leaves nothing to write down but the largest time there is. Past about a year a
    // browser keeps a cookie only as long as it chooses, whatever Max-Age says.
    let ends = if lifetime.is_finite() {
        issued_at + lifetime
    } else {
        f64::MAX
    };
    let expires_at = idle.map_or(ends, |idle| (issued_at + idle).min(ends));
    let max_age = lifetime.ceil().min(f64::from(u32::MAX)) as u64;
    let value = new_secret();
    let sign_in = Uuid::new_v4().to_string();
    let record = AccessTokenRecord::try_new(
        sign_in.clone(),
        session_cookie_digest(&value),
        person_id,
        issued_at,
        expires_at,
        None,
    )
    .map_err(|_| ApiError::bad_request())?
    .into_builder()
    .factors(factors)
    .build()
    .into_session_cookie();
    tokio::task::spawn_blocking(move || registry.store_access_token(&record))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(NewSessionCookie {
        sign_in,
        header: session_cookie_header(&value, max_age)?,
    })
}

async fn resolve_user(gateway: &Gateway, token: &str) -> Result<Person, ApiError> {
    let person = resolve_user_unnoted(gateway, token).await?;
    principals::note(gateway, &person);
    Ok(person)
}

async fn resolve_user_unnoted(gateway: &Gateway, token: &str) -> Result<Person, ApiError> {
    match resolve_digest(gateway, access_token_digest(token)).await {
        // Not a sign-in's token: a key provider may claim it as a key.
        Err(error)
            if error.status == StatusCode::UNAUTHORIZED
                && gateway
                    .access
                    .as_ref()
                    .is_some_and(|access| access.keys.is_some()) =>
        {
            keys::resolve(gateway, token)
                .await?
                .ok_or_else(ApiError::unauthorized)
        }
        other => other,
    }
}

/// The person a sign-in token belongs to, for what only that person's own sign-in may do: an API key
/// of any kind, a personal one or a service account's, is refused whatever it is narrowed to.
async fn resolve_sign_in_token(gateway: &Gateway, token: &str) -> Result<Person, ApiError> {
    resolve_sign_in_digest(gateway, access_token_digest(token)).await
}

/// [`resolve_sign_in_token`] for a sign-in known by its digest.
async fn resolve_sign_in_digest(gateway: &Gateway, digest: String) -> Result<Person, ApiError> {
    let person = resolve_digest(gateway, digest).await?;
    principals::note(gateway, &person);
    Ok(person)
}

/// [`resolve_user`] for what a key may not do for its person: it needs the person's own
/// sign-in, not a key narrowed to some of their grants.
async fn resolve_signed_in(gateway: &Gateway, token: &str) -> Result<Person, ApiError> {
    let person = resolve_user(gateway, token).await?;
    if ai6::is_key_narrowed(&person) || ai6::key_id(&person).is_some() {
        return Err(ApiError::refused(
            StatusCode::FORBIDDEN,
            "an API key cannot do this; sign in with a password or a sign-in token".to_owned(),
        ));
    }
    Ok(person)
}

/// Who an audit record names as acting: the person, and the key when they acted through one.
pub(crate) fn actor_of(person: &Person) -> String {
    match ai6::key_id(person) {
        Some(key) => format!("{} via key {key}", person.id),
        None => person.id.clone(),
    }
}

/// The person whose access token, or live [`StandIn`], has the digest `digest`.
async fn resolve_digest(gateway: &Gateway, digest: String) -> Result<Person, ApiError> {
    let standing_in = gateway
        .stand_ins
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&digest)
        .cloned();
    let person_id = match standing_in {
        Some(person_id) => person_id,
        None => {
            let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
            tokio::task::spawn_blocking(move || registry.find_access_token(&digest))
                .await
                .map_err(|_| ApiError::internal())?
                .map_err(|_| ApiError::internal())?
                .ok_or_else(ApiError::unauthorized)?
                .person_id()
                .to_owned()
        }
    };
    person_by_id(gateway, person_id).await
}

/// The person with ID `person_id` in the directory, now.
async fn person_by_id(gateway: &Gateway, person_id: String) -> Result<Person, ApiError> {
    let directory = gateway
        .access
        .as_ref()
        .ok_or_else(ApiError::unavailable)?
        .directory
        .clone();
    let mut person = tokio::task::spawn_blocking(move || {
        directory.lookup(Lookup {
            by: "id".to_owned(),
            value: person_id,
            ..Default::default()
        })
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?
    .ok_or_else(ApiError::unauthorized)?;
    // Only a key's own sign-in narrows a person; a directory's attribute of that name does not.
    ai6::clear_key(&mut person);
    Ok(person)
}

async fn issue_user_attach_token(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Json(request): Json<GrantRequest>,
) -> Result<Json<TokenResponse>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let mode = match request.mode.as_str() {
        "read" => AttachMode::Read,
        "write" => AttachMode::Write,
        _ => return Err(ApiError::bad_request()),
    };
    let grant = AttachGrant {
        operation_id: OperationId::new(request.operation_id)
            .map_err(|_| ApiError::bad_request())?,
        mission_id: MissionId::new(request.mission_id).map_err(|_| ApiError::bad_request())?,
        run_id: RunId::new(request.run_id).map_err(|_| ApiError::bad_request())?,
        mode,
    };
    authorize_attachment(&gateway, person, &grant).await?;
    Ok(Json(TokenResponse {
        token: gateway.store_attach_token(grant).await?,
    }))
}

async fn authorize_attachment(
    gateway: &Gateway,
    person: Person,
    grant: &AttachGrant,
) -> Result<(), ApiError> {
    gateway.require_run_relay().await?;
    // A Run registered at another gateway is as much this one's to attach to.
    let run = gateway
        .run_identity(&grant.run_id)
        .await
        .ok_or_else(|| ApiError::from(GatewayError::NotFound))?;
    if run != (grant.operation_id.clone(), grant.mission_id.clone()) {
        return Err(ApiError::forbidden());
    }
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let action = match grant.mode {
        AttachMode::Read => "run.read",
        AttachMode::Write => "run.input",
    };
    let request = operation_request(
        person,
        action,
        grant.operation_id.as_str(),
        &operation_tree(gateway).await?,
    );
    let decision = tokio::task::spawn_blocking(move || providers.authorizer.authorize(request))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    if !decision.allowed {
        return Err(ApiError::forbidden());
    }
    Ok(())
}

async fn access_session(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<AccessSession>, ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::internal)?;
    let token = bearer(&headers)?;
    let digest = access_token_digest(token);
    let record = tokio::task::spawn_blocking(move || registry.find_access_token(&digest))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::unauthorized)?;
    Ok(Json(AccessSession {
        token_id: record.token_id().to_owned(),
        person_id: record.person_id().to_owned(),
        expires_at: record.expires_at(),
    }))
}

async fn user_profile(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<UserProfile>, ApiError> {
    let token = bearer(&headers)?;
    let person = resolve_user(&gateway, token).await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let digest = access_token_digest(token);
    let record = tokio::task::spawn_blocking(move || registry.find_access_token(&digest))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::unauthorized)?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let station_records = tokio::task::spawn_blocking(move || registry.stations(Duration::MAX))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    let authorization_person = person.clone();
    let tree = OperationTree::from_check_ins(&station_records);
    observe_tree(&gateway, &tree);
    // The profile says what could be read and reads nothing.
    let authorizer = gateway.probing_authorizer()?;
    let (operations, stations, roster, config, global_actions, reports) =
        tokio::task::spawn_blocking(move || {
            let mut operation_ids: BTreeSet<String> =
                tree.operations().map(str::to_owned).collect();
            let mut stations = Vec::new();
            for station in &station_records {
                let station_id = station.station().to_owned();
                let mut actions = Vec::new();
                for &action in ai6::STATION_ACTIONS {
                    let allowed = authorizer
                        .authorize(AuthorizationRequest {
                            person: authorization_person.clone(),
                            action: action.to_owned(),
                            resource: format!("station:{station_id}"),
                            ancestors: Vec::new(),
                        })
                        .map_err(|_| ApiError::internal())?
                        .allowed;
                    if allowed {
                        actions.push(action.to_owned());
                    }
                }
                if !actions.is_empty() {
                    stations.push(UserStationAccess {
                        station_id,
                        actions,
                    });
                }
                for operation in &station.check_in().common.operations {
                    if let Ok(operation_id) = OperationId::new(operation.clone()) {
                        operation_ids.insert(operation_id.to_string());
                    }
                }
            }
            let mut operations = Vec::new();
            for operation_id in operation_ids {
                let mut actions = Vec::new();
                for &action in ai6::OPERATION_ACTIONS {
                    let allowed = authorizer
                        .authorize(operation_request(
                            authorization_person.clone(),
                            action,
                            &operation_id,
                            &tree,
                        ))
                        .map_err(|_| ApiError::internal())?
                        .allowed;
                    if allowed {
                        actions.push(action.to_owned());
                    }
                }
                let compartments: Vec<String> = authorizer
                    .compiled()
                    .map(|compiled| {
                        compiled
                            .person_compartments(&authorization_person, &operation_id)
                            .into_iter()
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                if !actions.is_empty() {
                    operations.push(UserOperationAccess {
                        name: tree.name(&operation_id),
                        operation_id,
                        parent: None,
                        actions,
                        compartments,
                    });
                }
            }
            // An ancestor is named only when the person may read its Missions.
            let readable: BTreeSet<String> = operations
                .iter()
                .filter(|access| access.actions.iter().any(|action| action == "mission.read"))
                .map(|access| access.operation_id.clone())
                .collect();
            for access in &mut operations {
                access.parent =
                    tree.visible_parent(&access.operation_id, |id| readable.contains(id));
            }
            stations.sort_by(|left, right| left.station_id.cmp(&right.station_id));
            let mut roster = Vec::new();
            for action in ["roster.read", "roster.manage", "audit.read"] {
                let allowed = authorizer
                    .authorize(AuthorizationRequest {
                        person: authorization_person.clone(),
                        action: action.to_owned(),
                        resource: roster::ROSTER_RESOURCE.to_owned(),
                        ancestors: Vec::new(),
                    })
                    .map_err(|_| ApiError::internal())?
                    .allowed;
                if allowed {
                    roster.push(action.to_owned());
                }
            }
            let mut config: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (kind, record) in roster::CONFIG_KINDS {
                for action in ["config.read", "config.manage"] {
                    let allowed = authorizer
                        .authorize(AuthorizationRequest {
                            person: authorization_person.clone(),
                            action: action.to_owned(),
                            resource: format!("config:{}", record.name()),
                            ancestors: Vec::new(),
                        })
                        .map_err(|_| ApiError::internal())?
                        .allowed;
                    // Changing the plugin family also takes plugin.manage.
                    let allowed = allowed
                        && (record != ai6::ConfigRecord::Plugin
                            || action != "config.manage"
                            || authorizer
                                .authorize(AuthorizationRequest {
                                    person: authorization_person.clone(),
                                    action: "plugin.manage".to_owned(),
                                    resource: libraries::RESOURCE.to_owned(),
                                    ancestors: Vec::new(),
                                })
                                .map_err(|_| ApiError::internal())?
                                .allowed);
                    if allowed {
                        config
                            .entry(kind.to_owned())
                            .or_default()
                            .push(action.to_owned());
                    }
                }
            }
            let mut global_actions = Vec::new();
            for (action, resource) in [
                ("access.read", ai6::CONFIG_ACCESS),
                ("access.manage", ai6::CONFIG_ACCESS),
                ("account.manage", ai6::CONFIG_ACCOUNTS),
                ("assistant.external", "config:assistant"),
                ("assistant.memory.admin", "config:assistant"),
                ("assistant.own_agent", "config:assistant"),
                ("compartment.manage", "compartment:*"),
                ("memory.write", "config:memory"),
                ("plugin.manage", "config:plugin"),
            ] {
                let allowed = authorizer
                    .authorize(AuthorizationRequest {
                        person: authorization_person.clone(),
                        action: action.to_owned(),
                        resource: resource.to_owned(),
                        ancestors: Vec::new(),
                    })
                    .map_err(|_| ApiError::internal())?
                    .allowed;
                if allowed {
                    global_actions.push(action.to_owned());
                }
            }
            // M's own Reports: `station.read` reads them, `station.configure` assesses them.
            let mut reports = Vec::new();
            for action in ["station.read", "station.configure"] {
                let allowed = authorizer
                    .authorize(AuthorizationRequest {
                        person: authorization_person.clone(),
                        action: action.to_owned(),
                        resource: reports::M_RESOURCE.to_owned(),
                        ancestors: Vec::new(),
                    })
                    .map_err(|_| ApiError::internal())?
                    .allowed;
                if allowed {
                    reports.push(action.to_owned());
                }
            }
            Ok::<_, ApiError>((
                operations,
                stations,
                roster,
                config,
                global_actions,
                reports,
            ))
        })
        .await
        .map_err(|_| ApiError::internal())??;
    Ok(Json(UserProfile {
        display_name: principals::shown_name(&person),
        initials: principals::shown_initials(&person),
        person_id: person.id,
        name: person.name,
        groups: person.groups,
        expires_at: record.expires_at(),
        operations,
        stations,
        roster,
        config,
        global_actions,
        reports,
        moneypenny: gateway.assistant().is_some(),
    }))
}

async fn authorize_operation_action(
    gateway: &Gateway,
    person: Person,
    operation_id: &OperationId,
    action: &'static str,
) -> Result<(), ApiError> {
    authorize_resource_action(
        gateway,
        person,
        tree::operation_resource(operation_id.as_str()),
        action,
    )
    .await
}

/// The tree of Operations from the Stations' latest check-ins; empty without a Registry.
async fn operation_tree(gateway: &Gateway) -> Result<OperationTree, ApiError> {
    let Some(registry) = gateway.registry.clone() else {
        return Ok(OperationTree::default());
    };
    let tree = tokio::task::spawn_blocking(move || registry.stations(Duration::MAX))
        .await
        .map_err(|_| ApiError::internal())?
        .map(|records| OperationTree::from_check_ins(&records))
        .map_err(|_| ApiError::internal())?;
    observe_tree(gateway, &tree);
    Ok(tree)
}

/// Every Operation the gateway knows of: from the Stations' check-ins and its roster.
async fn known_operations(gateway: &Gateway) -> Vec<String> {
    let mut known: BTreeSet<String> = BTreeSet::new();
    if let Ok(tree) = operation_tree(gateway).await {
        known.extend(tree.operations().map(str::to_owned));
    }
    if let Some(registry) = gateway.registry.clone()
        && let Ok(Ok(stations)) =
            tokio::task::spawn_blocking(move || registry.stations(Duration::MAX)).await
    {
        for station in stations {
            known.extend(station.into_check_in().common.operations);
        }
    }
    if let Some(source) = gateway.roster.clone()
        && let Ok(Ok(definitions)) = tokio::task::spawn_blocking(move || {
            source.definitions(ai6::ConfigRecord::Operation, &ai6::ConfigScope::Global)
        })
        .await
    {
        known.extend(definitions.records.into_iter().map(|(id, _)| id));
    }
    known.into_iter().collect()
}

/// Tells the access policy the tree the Stations last published, so Operation policies are
/// checked against it.
fn observe_tree(gateway: &Gateway, tree: &OperationTree) {
    if let Some(access) = &gateway.access_admin {
        access.observe_lineage(access_admin::tree_lineage(tree));
    }
}

async fn authorize_resource_action(
    gateway: &Gateway,
    person: Person,
    resource: String,
    action: &'static str,
) -> Result<(), ApiError> {
    if resource_action_allowed(gateway, person, resource, action).await? {
        Ok(())
    } else {
        Err(ApiError::forbidden())
    }
}

/// Whether `person` holds `action` on `resource`, for what a view only shows to who does.
async fn resource_action_allowed(
    gateway: &Gateway,
    person: Person,
    resource: String,
    action: &'static str,
) -> Result<bool, ApiError> {
    let authorizer = gateway.authorizer()?;
    let request = resource_request(person, action, resource, &operation_tree(gateway).await?);
    let decision = tokio::task::spawn_blocking(move || authorizer.authorize(request))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(decision.allowed)
}

async fn ensure_station_registered(
    registry: &Arc<dyn RegistryBackend>,
    station_id: &str,
) -> Result<ai6::StationRecord, ApiError> {
    let registry = registry.clone();
    let station_id = station_id.to_owned();
    tokio::task::spawn_blocking(move || {
        registry
            .stations(Duration::MAX)
            .map_err(|_| ApiError::internal())?
            .into_iter()
            .find(|station| station.station() == station_id)
            .ok_or_else(|| ApiError::from(GatewayError::NotFound))
    })
    .await
    .map_err(|_| ApiError::internal())?
}

async fn get_user_station_settings(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station_id): Path<String>,
) -> Result<Json<StationSettingsResponse>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    StationSettings::try_new(station_id.clone(), 1).map_err(|_| ApiError::bad_request())?;
    authorize_resource_action(
        &gateway,
        person,
        format!("station:{station_id}"),
        "station.read",
    )
    .await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let station = ensure_station_registered(&registry, &station_id).await?;
    let execution_enabled = station
        .check_in()
        .common
        .roles
        .iter()
        .any(|role| role == "execution");
    let station_key = station_id.clone();
    let registry = registry.clone();
    let settings = tokio::task::spawn_blocking(move || registry.station_settings(&station_key))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    let (max_concurrent_missions, limits, configured) = match settings {
        Some(settings) => (
            settings.max_concurrent_missions(),
            settings.resource_limits(),
            true,
        ),
        None => (
            station.check_in().common.capacity,
            ai6::ResourceLimits::default(),
            false,
        ),
    };
    Ok(Json(StationSettingsResponse {
        station_id,
        max_concurrent_missions,
        min_free_memory_mb: limits.min_free_memory_mb,
        max_cpu_percent: limits.max_cpu_percent,
        configured,
        execution_enabled,
    }))
}

async fn put_user_station_settings(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station_id): Path<String>,
    Json(request): Json<UpdateStationSettings>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let settings = StationSettings::try_new(station_id.clone(), request.max_concurrent_missions)
        .map_err(|_| ApiError::bad_request())?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        format!("station:{station_id}"),
        "station.configure",
    )
    .await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let station = ensure_station_registered(&registry, &station_id).await?;
    let execution_enabled = station
        .check_in()
        .common
        .roles
        .iter()
        .any(|role| role == "execution");
    if !execution_enabled {
        return Err(ApiError::from(GatewayError::Conflict));
    }
    let station = station_id.clone();
    let write_registry = registry.clone();
    let mut changed = vec!["max_concurrent_missions"];
    if request.min_free_memory_mb.is_some() {
        changed.push("min_free_memory_mb");
    }
    if request.max_cpu_percent.is_some() {
        changed.push("max_cpu_percent");
    }
    tokio::task::spawn_blocking(move || {
        let current = write_registry
            .station_settings(&station)?
            .map(|settings| settings.resource_limits())
            .unwrap_or_default();
        let limits = ai6::ResourceLimits::new(
            request
                .min_free_memory_mb
                .unwrap_or(current.min_free_memory_mb),
            request.max_cpu_percent.unwrap_or(current.max_cpu_percent),
        );
        write_registry.set_station_settings(
            &station,
            &settings.into_builder().resource_limits(limits)?.build(),
        )
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::bad_request())?;
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "station.settings.update".to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station_id}")),
        target: changed.join(", "),
        at: unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.record_audit(&audit))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(StatusCode::NO_CONTENT)
}

/// Refuses an Operation no Station lists, as a checkout (`operations`) or as one it may place
/// Missions of (`runnable_operations`, which covers Operations on a remote Theater).
async fn ensure_operation_registered(
    registry: &Arc<dyn RegistryBackend>,
    operation_id: &OperationId,
) -> Result<(), ApiError> {
    if registered_operations(registry)
        .await?
        .contains(operation_id.as_str())
    {
        Ok(())
    } else {
        Err(ApiError::from(GatewayError::NotFound))
    }
}

/// The Operations some Station lists, as a checkout or as one it may place Missions of: the
/// ones a read of an Operation is answered for. A Mission or a grant may still name one a
/// Station no longer lists.
pub(crate) async fn registered_operations(
    registry: &Arc<dyn RegistryBackend>,
) -> Result<BTreeSet<String>, ApiError> {
    let registry = registry.clone();
    tokio::task::spawn_blocking(move || {
        registry
            .stations(Duration::MAX)
            .map(|stations| {
                stations
                    .iter()
                    .flat_map(|station| {
                        let common = &station.check_in().common;
                        common
                            .operations
                            .iter()
                            .chain(&common.runnable_operations)
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .collect()
            })
            .map_err(|_| ApiError::internal())
    })
    .await
    .map_err(|_| ApiError::internal())?
}

async fn list_user_agent_roles(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Json<Vec<AgentRoleResponse>>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation_id, "agent.read").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let operation = operation_id.to_string();
    let roles = tokio::task::spawn_blocking(move || {
        let mut roles = BTreeMap::new();
        let headquarters = registry.headquarters().map_err(|_| ApiError::internal())?;
        if let Some(headquarters) = headquarters {
            let stations = registry
                .stations(Duration::MAX)
                .map_err(|_| ApiError::internal())?;
            if let Some(station) = stations
                .iter()
                .find(|station| station.station() == headquarters.station())
            {
                for role in station.check_in().agent_roles.iter().flatten() {
                    if role.validate().is_ok() {
                        roles.insert(role.id.clone(), (role.clone(), false));
                    }
                }
            }
        }
        for role in registry
            .list_agent_roles(&operation)
            .map_err(|_| ApiError::internal())?
        {
            roles.insert(role.id.clone(), (role, true));
        }
        Ok::<_, ApiError>(
            roles
                .into_values()
                .map(|(role, operation_override)| AgentRoleResponse {
                    role,
                    operation_override,
                })
                .collect::<Vec<_>>(),
        )
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(Json(roles))
}

async fn user_agent_role_form(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Json<ai6::RecordForm>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation_id, "agent.configure").await?;
    let registry = gateway
        .registry
        .as_ref()
        .ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(registry, &operation_id).await?;
    ai6::directorates::m::records::EditorForm::AgentRole
        .form()
        .map(Json)
        .map_err(|_| ApiError::internal())
}

async fn put_user_agent_role(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, role_id)): Path<(String, String)>,
    Json(role): Json<AgentRole>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    if role.id != role_id || role.validate().is_err() {
        return Err(ApiError::bad_request());
    }
    authorize_operation_action(&gateway, person.clone(), &operation_id, "agent.configure").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let operation = operation_id.to_string();
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "agent.role.update".to_owned(),
        operation: operation.clone(),
        resource: None,
        target: role.id.clone(),
        at: unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.put_agent_role(&operation, &role))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::bad_request())?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    tokio::task::spawn_blocking(move || registry.record_audit(&audit))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_user_agent_role(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, role_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    if role_id.is_empty()
        || role_id.len() > 128
        || !role_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return Err(ApiError::bad_request());
    }
    authorize_operation_action(&gateway, person.clone(), &operation_id, "agent.configure").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let operation = operation_id.to_string();
    let role = role_id.clone();
    let removed =
        tokio::task::spawn_blocking(move || registry.remove_agent_role(&operation, &role))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::internal())?;
    if !removed {
        return Err(ApiError::from(GatewayError::NotFound));
    }
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "agent.role.remove".to_owned(),
        operation: operation_id.to_string(),
        resource: None,
        target: role_id,
        at: unix_timestamp()?,
    };
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    tokio::task::spawn_blocking(move || registry.record_audit(&audit))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QuarantineRequest {
    reason: String,
}

fn valid_agent_id(agent_id: &str) -> bool {
    !agent_id.is_empty()
        && agent_id.len() <= 128
        && agent_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

async fn list_user_quarantines(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Json<Vec<Quarantine>>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation_id, "agent.read").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let operation = operation_id.to_string();
    let records = tokio::task::spawn_blocking(move || registry.quarantines())
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(Json(
        records
            .into_iter()
            .filter(|record| {
                record
                    .operation
                    .as_deref()
                    .is_none_or(|own| own == operation)
            })
            .collect(),
    ))
}

async fn quarantine_user_agent(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, agent_id)): Path<(String, String)>,
    Json(request): Json<QuarantineRequest>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    let reason = request.reason.trim().to_owned();
    if !valid_agent_id(&agent_id)
        || reason.is_empty()
        || reason.chars().count() > 512
        || reason.chars().any(char::is_control)
    {
        return Err(ApiError::bad_request());
    }
    authorize_operation_action(&gateway, person.clone(), &operation_id, "agent.configure").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let at = unix_timestamp()?;
    let record = Quarantine::new(
        agent_id.clone(),
        Some(operation_id.to_string()),
        reason,
        person.id.clone(),
        at,
    );
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "agent.quarantine".to_owned(),
        operation: operation_id.to_string(),
        resource: None,
        target: agent_id,
        at,
    };
    tokio::task::spawn_blocking(move || {
        registry.quarantine_agent(&record)?;
        registry.record_audit(&audit)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    Ok(StatusCode::CREATED)
}

/// An audit record with the name of the person who acted, when the gateway has seen them sign in.
#[derive(Serialize)]
struct AuditEntry {
    #[serde(flatten)]
    record: AuditRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor_name: Option<String>,
}

/// One read of the audit log: what the person may read, and where to go on from.
struct AuditListing {
    entries: Vec<AuditEntry>,
    /// Where the next page starts, when there are older records to look at.
    next: Option<ai6::AuditCursor>,
    /// Whether the log held more than the Registry reads, so the oldest were not looked at.
    cut: bool,
}

async fn user_audit(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<UserAuditQuery>,
) -> Result<Response, ApiError> {
    let listing = audit_listing(gateway, headers, query).await?;
    let mut response = Json(listing.entries).into_response();
    // Where the next page starts, and whether the log held more than the Registry reads.
    if let Some(cursor) = listing
        .next
        .and_then(|cursor| HeaderValue::from_str(&cursor.to_string()).ok())
    {
        response
            .headers_mut()
            .insert(HeaderName::from_static("x-audit-next"), cursor);
    }
    if listing.cut {
        response.headers_mut().insert(
            HeaderName::from_static("x-audit-cut"),
            HeaderValue::from_static("true"),
        );
    }
    Ok(response)
}

async fn audit_listing(
    gateway: Gateway,
    headers: HeaderMap,
    query: UserAuditQuery,
) -> Result<AuditListing, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_filter = query
        .operation_id
        .map(OperationId::new)
        .transpose()
        .map_err(|_| ApiError::bad_request())?
        .map(|operation| operation.to_string());
    if operation_filter.is_some() && query.station_id.is_some() {
        return Err(ApiError::bad_request());
    }
    let station_filter = query
        .station_id
        .map(|station_id| {
            StationSettings::try_new(station_id.clone(), 1)
                .map(|_| station_id)
                .map_err(|_| ApiError::bad_request())
        })
        .transpose()?;
    let limit = audit_page(query.limit, &gateway.config.unex().timeline)
        .ok_or_else(ApiError::bad_request)?;
    let action_filter = match query.action {
        Some(prefix) if prefix.is_empty() || prefix.chars().any(char::is_control) => {
            return Err(ApiError::bad_request());
        }
        other => other,
    };
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let authorizer = gateway.authorizer()?;
    let tree = operation_tree(&gateway).await?;
    if let Some(operation_id) = &operation_filter {
        let scoped_authorizer = authorizer.clone();
        let request = operation_request(person.clone(), "audit.read", operation_id, &tree);
        let allowed = tokio::task::spawn_blocking(move || scoped_authorizer.authorize(request))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::internal())?
            .allowed;
        if !allowed {
            return Err(ApiError::forbidden());
        }
    } else if let Some(station_id) = &station_filter {
        let registry_check = registry.clone();
        ensure_station_registered(&registry_check, station_id).await?;
        let scoped_authorizer = authorizer.clone();
        let scoped_person = person.clone();
        let resource = format!("station:{station_id}");
        let allowed = tokio::task::spawn_blocking(move || {
            scoped_authorizer.authorize(AuthorizationRequest {
                person: scoped_person,
                action: "audit.read".to_owned(),
                resource,
                ancestors: Vec::new(),
            })
        })
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?
        .allowed;
        if !allowed {
            return Err(ApiError::forbidden());
        }
    }
    let before = query
        .before
        .as_deref()
        .map(|text| ai6::AuditCursor::parse(text).ok_or_else(ApiError::bad_request))
        .transpose()?;
    let timeline = &gateway.config.unex().timeline;
    let page_size = timeline
        .max_audit_page
        .get()
        .and_then(|most| usize::try_from(most).ok())
        .unwrap_or(500);
    let scan = timeline.audit_scan;
    let (entries, next, cut) = tokio::task::spawn_blocking(move || {
        // The Operation and the Station are asked of the Registry, so a record is found however
        // many newer ones there are; what the person may read is judged here, page after page,
        // until `limit` of them are found, the records run out or `scan` records were read.
        let mut asked = ai6::AuditQuery::new(page_size);
        if let Some(prefix) = action_filter {
            asked = asked.action(prefix);
        }
        if let Some(operation_id) = &operation_filter {
            asked = asked.operation(operation_id.clone());
        }
        if let Some(station_id) = &station_filter {
            asked = asked.station(station_id.clone());
        }
        asked.before = before;
        let mut visible = Vec::new();
        let (mut scanned, mut next, mut cut) = (0_u64, None, false);
        'pages: loop {
            let page = registry
                .audit_page(&asked)
                .map_err(|_| ApiError::internal())?;
            cut |= page.cut;
            let held = page.records.len();
            for (index, record) in page.records.into_iter().enumerate() {
                scanned += 1;
                let after = ai6::AuditCursor::after(&record);
                // A crossing belongs to both sides: the reader's Operation and what it read.
                let crossed = record
                    .resource
                    .as_deref()
                    .and_then(|resource| resource.strip_prefix("operation:"));
                let resource = tree::audit_resource(record.resource.as_deref(), &record.operation);
                let allowed = authorizer
                    .authorize(resource_request(
                        person.clone(),
                        "audit.read",
                        resource,
                        &tree,
                    ))
                    .map_err(|_| ApiError::internal())?
                    .allowed
                    || (crossed.is_some()
                        && authorizer
                            .authorize(operation_request(
                                person.clone(),
                                "audit.read",
                                &record.operation,
                                &tree,
                            ))
                            .map_err(|_| ApiError::internal())?
                            .allowed);
                if allowed {
                    visible.push(record);
                }
                let spent = scan.get().is_some_and(|most| scanned >= most);
                if visible.len() == limit || spent {
                    if index + 1 < held || page.next.is_some() {
                        next = Some(after);
                    }
                    break 'pages;
                }
            }
            match page.next {
                Some(cursor) => asked.before = Some(cursor),
                None => break,
            }
        }
        Ok::<_, ApiError>((visible, next, cut))
    })
    .await
    .map_err(|_| ApiError::internal())??;
    let people = principals::named(
        &gateway,
        entries
            .iter()
            .map(|record| principals::actor_person(&record.actor).to_owned())
            .collect(),
    )
    .await?;
    let entries = entries
        .into_iter()
        .map(|record| AuditEntry {
            actor_name: people
                .get(principals::actor_person(&record.actor))
                .map(|person| person.label().to_owned()),
            record,
        })
        .collect();
    Ok(AuditListing { entries, next, cut })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserAuditQuery {
    operation_id: Option<String>,
    station_id: Option<String>,
    /// Only the records whose action starts with this (`run.context`, `internal.read`).
    action: Option<String>,
    /// Only the records older than the one whose `AT~ID` this is: what the `x-audit-next` header of
    /// the answer before gave.
    before: Option<String>,
    limit: Option<usize>,
}

/// The run a Run record says.
fn mission_run(record: &ai6::RunRecord) -> MissionRun {
    MissionRun {
        route: record
            .ran_on
            .as_ref()
            .map(|ran_on| ran_on.route.clone())
            .or_else(|| {
                record.launch.as_ref().map(|launch| {
                    ai6::RouteRef::new(
                        launch.handler.clone(),
                        launch.model.clone(),
                        launch.pool.clone(),
                    )
                })
            }),
        roster_revision: record
            .ran_on
            .as_ref()
            .and_then(|ran_on| ran_on.revision.clone()),
        restrictions: record.restrictions.clone(),
        loadouts: record.loadouts.clone(),
        account: record.account.clone(),
        state: record
            .result
            .as_ref()
            .map(|result| result.state.to_string()),
        changes: record.result.as_ref().and_then(|result| result.changes),
        verdict: record.verdict.clone(),
        deliverables: record
            .deliverables
            .iter()
            .map(ToString::to_string)
            .collect(),
        evidence: record.evidence.clone(),
        open_deliverables: if record.result.as_ref().is_some_and(|result| {
            result.state == ai6::directorates::m::mission::MissionState::Verifying
        }) {
            ai6::wire::missions::Undelivered::of(&ai6::directorates::m::deliverables::open(
                record,
                &record.evidence,
            ))
            .open
        } else {
            Vec::new()
        },
        evidence_flags: record.evidence_flags(),
        probe_requested: record.probe_requested,
        recommendation: record.recommendation.clone(),
        starts: record.starts.clone(),
        final_report: None,
        number: record.number,
        run_id: record.id.clone(),
        handle: record.handle.clone(),
        provider_id: record.provider_id.clone(),
        predecessor: record.predecessor.clone(),
        station: record.station.clone(),
        theater: record.theater.clone(),
        status: serde_json::to_value(record.status)
            .ok()
            .and_then(|status| status.as_str().map(str::to_owned))
            .unwrap_or_default(),
        lost: record.lost.clone(),
        ended_by: record.ended_by.clone(),
        last_activity_at: record.last_activity_at,
        checkpoint_branch: record
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.branch.clone()),
    }
}

/// The runs at each Mission among `records`, in run order.
fn runs_by_mission(records: Vec<ai6::RunRecord>) -> BTreeMap<String, Vec<MissionRun>> {
    let mut attempts = BTreeMap::<String, Vec<MissionRun>>::new();
    for record in &records {
        attempts
            .entry(record.mission_id.clone())
            .or_default()
            .push(mission_run(record));
    }
    for list in attempts.values_mut() {
        list.sort_by_key(|attempt| attempt.number);
    }
    attempts
}

#[derive(Deserialize)]
struct GrantRequest {
    operation_id: String,
    mission_id: String,
    run_id: String,
    mode: String,
}

#[derive(Serialize)]
struct TokenResponse {
    token: String,
}

#[derive(Deserialize)]
struct ExchangeRequest {
    token: String,
}

#[derive(Debug, Deserialize)]
struct AfterQuery {
    after: Option<u64>,
}

async fn register_run(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Json(request): Json<ai6::wire::RunRegistration>,
) -> Result<(StatusCode, Json<ai6_diptel::station::RunRegistered>), ApiError> {
    let registered = register_for_station(&gateway, &caller, bearer(&headers)?, request).await?;
    Ok((StatusCode::CREATED, Json(registered)))
}

/// Registers the Run a Station names, and says which event it takes next and how much output.
/// The HTTP route and the Station's link both come here, so a Run is registered one way.
pub(crate) async fn register_for_station(
    gateway: &Gateway,
    caller: &StationCaller,
    token: &str,
    request: ai6::wire::RunRegistration,
) -> Result<ai6_diptel::station::RunRegistered, ApiError> {
    let station = match caller {
        StationCaller::Station { id, .. } => {
            if let Some(named) = &request.station {
                caller.admits(named)?;
            }
            Some(id.clone())
        }
        StationCaller::Shared => request.station,
    };
    if let Some(station) = &station {
        ai6::StationSettings::try_new(station.clone(), 1).map_err(|_| ApiError::bad_request())?;
    }
    let run_id = RunId::new(request.run_id).map_err(|_| ApiError::bad_request())?;
    let operation_id =
        OperationId::new(request.operation_id).map_err(|_| ApiError::bad_request())?;
    let mission_id = MissionId::new(request.mission_id).map_err(|_| ApiError::bad_request())?;
    gateway
        .register_run_as(
            token,
            caller,
            operation_id.clone(),
            mission_id.clone(),
            run_id.clone(),
            station.as_deref(),
        )
        .await?;
    if let Some(brief) = request.mission {
        gateway
            .publish_mission_brief(token, operation_id, mission_id, brief)
            .await?;
    }
    let next_sequence = gateway.next_sequence(token, &run_id).await?;
    let terminal_bytes = gateway.terminal_bytes(&run_id);
    Ok(ai6_diptel::station::RunRegistered::new(
        next_sequence,
        u64::try_from(terminal_bytes).ok(),
    ))
}

async fn publish_lifecycle(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path((run, sequence)): Path<(String, u64)>,
    Json(request): Json<ai6_diptel::station::LifecycleReport>,
) -> Result<StatusCode, ApiError> {
    lifecycle_for_station(&gateway, &caller, bearer(&headers)?, run, sequence, request).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Publishes one lifecycle event of a Run for a Station; the HTTP route and the link both come
/// here.
pub(crate) async fn lifecycle_for_station(
    gateway: &Gateway,
    caller: &StationCaller,
    token: &str,
    run: String,
    sequence: u64,
    request: ai6_diptel::station::LifecycleReport,
) -> Result<(), ApiError> {
    let run_id = RunId::new(run).map_err(|_| ApiError::bad_request())?;
    caller
        .admits_run(
            gateway,
            &run_id,
            "POST /v1/station/runs/{run_id}/lifecycle/{sequence}",
        )
        .await?;
    let state =
        ai6_diptel::from_word::<RunState>(&request.state).ok_or_else(ApiError::bad_request)?;
    if request
        .reason
        .as_deref()
        .is_some_and(|reason| !ai6_diptel::valid_reason(reason))
    {
        return Err(ApiError::bad_request());
    }
    gateway
        .publish_lifecycle(
            token,
            LifecycleEvent {
                operation_id: OperationId::new(request.operation_id)
                    .map_err(|_| ApiError::bad_request())?,
                mission_id: MissionId::new(request.mission_id)
                    .map_err(|_| ApiError::bad_request())?,
                run_id,
                state,
                reason: request.reason,
                sequence,
            },
        )
        .await?;
    Ok(())
}

async fn publish_terminal_output(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path((run, sequence)): Path<(String, u64)>,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    terminal_for_station(
        &gateway,
        &caller,
        bearer(&headers)?,
        run,
        sequence,
        body.to_vec(),
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}

/// Publishes terminal output of a Run for a Station; the HTTP route and the link both come here.
pub(crate) async fn terminal_for_station(
    gateway: &Gateway,
    caller: &StationCaller,
    token: &str,
    run: String,
    sequence: u64,
    bytes: Vec<u8>,
) -> Result<(), ApiError> {
    let run_id = RunId::new(run).map_err(|_| ApiError::bad_request())?;
    caller
        .admits_run(
            gateway,
            &run_id,
            "POST /v1/station/runs/{run_id}/terminal/{sequence}",
        )
        .await?;
    gateway
        .publish_terminal_output(token, run_id, sequence, bytes)
        .await?;
    Ok(())
}

async fn ingest_event(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path((run, sequence)): Path<(String, u64)>,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let run_id = RunId::new(run).map_err(|_| ApiError::bad_request())?;
    caller
        .admits_run(
            &gateway,
            &run_id,
            "POST /v1/station/runs/{run_id}/events/{sequence}",
        )
        .await?;
    gateway
        .ingest(bearer(&headers)?, &run_id, sequence, body.to_vec())
        .await?;
    Ok(StatusCode::ACCEPTED)
}

async fn issue_attach_token(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Json(request): Json<GrantRequest>,
) -> Result<Json<TokenResponse>, ApiError> {
    let run_id = RunId::new(request.run_id).map_err(|_| ApiError::bad_request())?;
    caller
        .admits_run(&gateway, &run_id, "POST /v1/station/attach-grants")
        .await?;
    let mode = match request.mode.as_str() {
        "read" => AttachMode::Read,
        "write" => AttachMode::Write,
        _ => return Err(ApiError::bad_request()),
    };
    let token = gateway
        .issue_attach_token(
            bearer(&headers)?,
            AttachGrant {
                operation_id: OperationId::new(request.operation_id)
                    .map_err(|_| ApiError::bad_request())?,
                mission_id: MissionId::new(request.mission_id)
                    .map_err(|_| ApiError::bad_request())?,
                run_id,
                mode,
            },
        )
        .await?;
    Ok(Json(TokenResponse { token }))
}

async fn exchange_attach_token(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(request): Json<ExchangeRequest>,
) -> Result<Response, ApiError> {
    require_origin(&gateway, &headers)?;
    gateway.attach_try(
        &headers,
        connection.map(|Extension(ConnectInfo(address))| address),
    )?;
    let ticket = gateway.exchange_attach_token(&request.token).await?;
    let cookie = format!(
        "ai6_attach={ticket}; Path=/v1/socket; HttpOnly; Secure; SameSite=Strict; Max-Age={}",
        gateway.config.attach_token_ttl().as_secs().max(1)
    );
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(|_| ApiError::internal())?,
    );
    Ok(response)
}

/// How long an input poll is held: `wait_ms`, else the `controls` table's wait.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InputPoll {
    wait_ms: Option<u64>,
    /// The Station asking, which a Station that holds the shared token names itself; a certified
    /// one is its certificate's.
    station: Option<String>,
}

async fn next_agent_input(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<crate::station_auth::StationCaller>,
    Query(poll): Query<InputPoll>,
) -> Result<Response, ApiError> {
    gateway.authenticate_station(bearer(&headers)?)?;
    // A Station takes the input of its own Runs and no other's; a caller that names none takes
    // only the input of Runs no Station is known to hold.
    let named = match (&caller, poll.station) {
        (crate::station_auth::StationCaller::Station { id, .. }, _) => Some(id.clone()),
        (crate::station_auth::StationCaller::Shared, named) => named,
    };
    if let Some(named) = &named {
        caller.admits(named)?;
        // The name is part of a mail address, so only one a Station can have is taken.
        ai6::StationSettings::try_new(named.clone(), 1).map_err(|_| ApiError::bad_request())?;
    }
    let table = &gateway.config.unex().controls;
    let wait = poll
        .wait_ms
        .map_or(table.poll_wait.0, Duration::from_millis);
    let wait = table
        .max_poll_wait
        .get()
        .map_or(wait, |most| wait.min(most));
    // A certified Station takes its own post and no other: only a caller of the shared token also
    // drains what is left of the Runs no Station holds.
    let shared = matches!(caller, crate::station_auth::StationCaller::Shared);
    let input = match gateway
        .take_agent_input(named.as_deref(), shared, wait)
        .await
    {
        Ok(input) => input,
        Err(error) => {
            tracing::warn!("terminal input cannot be taken: {error}");
            return Err(ApiError::unavailable());
        }
    };
    let Some(input) = input else {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(Body::empty())
            .map_err(|_| ApiError::internal());
    };
    let mut response = Response::new(Body::from(input.frame));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        "content-type",
        HeaderValue::from_static("application/vnd.ai6.guatiao"),
    );
    response.headers_mut().insert(
        "x-ai6-operation-id",
        HeaderValue::from_str(input.operation_id.as_str()).map_err(|_| ApiError::internal())?,
    );
    response.headers_mut().insert(
        "x-ai6-mission-id",
        HeaderValue::from_str(input.mission_id.as_str()).map_err(|_| ApiError::internal())?,
    );
    response.headers_mut().insert(
        "x-ai6-run-id",
        HeaderValue::from_str(input.run_id.as_str()).map_err(|_| ApiError::internal())?,
    );
    Ok(response)
}

async fn websocket_attach(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(run): Path<String>,
    Query(after): Query<AfterQuery>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    require_origin(&gateway, &headers)?;
    gateway.attach_try(
        &headers,
        connection.map(|Extension(ConnectInfo(address))| address),
    )?;
    let cookie = headers
        .get(COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(attach_cookie)
        .ok_or_else(ApiError::unauthorized)?;
    let run_id = RunId::new(run).map_err(|_| ApiError::bad_request())?;
    let attachment = gateway
        .attach(&run_id, cookie, after.after.unwrap_or(0))
        .await?;
    let max_write_buffer = gateway
        .config
        .limits
        .max_frame_bytes
        .saturating_mul(2)
        .max(gateway.config.limits.socket_buffer_bytes);
    Ok(upgrade
        .max_message_size(gateway.config.limits.max_frame_bytes)
        .max_frame_size(gateway.config.limits.max_frame_bytes)
        .max_write_buffer_size(max_write_buffer)
        .protocols(["ai6.guatiao"])
        .on_upgrade(move |socket| {
            serve_socket(
                browser_link::AppSocket::websocket(socket),
                gateway,
                attachment,
                run_id,
            )
        }))
}

async fn serve_socket(
    socket: browser_link::AppSocket,
    gateway: Gateway,
    attachment: Attachment,
    run_id: RunId,
) {
    let mut attachment = attachment;
    let replay = std::mem::take(&mut attachment.replay);
    let (mode, connection_id, expires) = (
        attachment.mode,
        attachment.connection_id.clone(),
        attachment.expires,
    );
    let browser_link::AppSocket {
        mut sender,
        mut receiver,
    } = socket;
    for frame in replay {
        if sender.send(Message::Binary(frame.into())).await.is_err() {
            gateway.disconnect_connection(&run_id, &connection_id).await;
            return;
        }
    }
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(expires)) => {
                let _ = sender.send(Message::Close(Some(CloseFrame {
                    code: 1008,
                    reason: "attachment credential expired".into(),
                }))).await;
                break;
            }
            message = receiver.next() => match message {
                Some(Ok(Message::Binary(frame))) if mode == AttachMode::Write => {
                    if let Err(error) = gateway.submit_input(&run_id, &connection_id, frame.to_vec()).await {
                        // The viewer shows why the input did not go, when it is no fault of its own.
                        let close = match error {
                            GatewayError::NoStation | GatewayError::StationAway => {
                                Message::Close(Some(CloseFrame {
                                    code: 1013,
                                    reason: error.to_string().into(),
                                }))
                            }
                            _ => close_policy(),
                        };
                        let _ = sender.send(close).await;
                        break;
                    }
                }
                Some(Ok(Message::Binary(_))) | Some(Ok(Message::Text(_))) => {
                    let _ = sender.send(close_policy()).await;
                    break;
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(Message::Ping(payload))) => {
                    if sender.send(Message::Pong(payload)).await.is_err() { break; }
                }
                Some(Ok(Message::Pong(_))) => {}
            },
            event = attachment.next_frame(&gateway) => match event {
                Some(frame) => {
                    if sender.send(Message::Binary(frame.into())).await.is_err() { break; }
                }
                None => break,
            }
        }
    }
    gateway.disconnect_connection(&run_id, &connection_id).await;
}

fn close_policy() -> Message {
    Message::Close(Some(CloseFrame {
        code: 1008,
        reason: "write authorization is required".into(),
    }))
}

fn require_origin(gateway: &Gateway, headers: &HeaderMap) -> Result<(), ApiError> {
    origin_check(gateway, headers).map_err(|_| ApiError::forbidden())
}

/// Which check a refused login failed. The caller is told only that the request is not
/// authorized; the journal gets the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginCheck {
    /// The request names no `Origin`.
    OriginMissing,
    /// The `Origin` is not the public origin.
    OriginMismatch,
    /// `X-Forwarded-Proto` is not `https`.
    ForwardedProto,
    /// The proxy secret header is absent or differs from the configured secret.
    ProxySecret,
    /// The proxy's identity header is empty, too long, lists several names or is not text.
    ProxyIdentity,
    /// The directory holds nobody the proxy's identity names.
    DirectoryMiss,
}

impl LoginCheck {
    fn name(self) -> &'static str {
        match self {
            Self::OriginMissing => "origin header missing",
            Self::OriginMismatch => "origin is not the public origin",
            Self::ForwardedProto => "forwarded protocol is not https",
            Self::ProxySecret => "proxy secret does not match",
            Self::ProxyIdentity => "proxy identity header is unusable",
            Self::DirectoryMiss => "directory has no such person",
        }
    }
}

fn origin_check(gateway: &Gateway, headers: &HeaderMap) -> Result<(), LoginCheck> {
    let origin = headers
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .ok_or(LoginCheck::OriginMissing)?;
    if origin != gateway.public_origin() {
        return Err(LoginCheck::OriginMismatch);
    }
    let forwarded_proto = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok());
    // A loopback origin is plain HTTP, reached with no proxy to say otherwise.
    let wanted = if gateway.public_origin().starts_with("http://") {
        [None, Some("http")]
    } else {
        [Some("https"), Some("https")]
    };
    if !wanted.contains(&forwarded_proto) {
        return Err(LoginCheck::ForwardedProto);
    }
    Ok(())
}

/// Whether `authority` (host and optional port of an origin) is this machine: `localhost` or a
/// loopback address.
fn is_loopback_authority(authority: &str) -> bool {
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    !authority.contains(['/', '?', '#', '@'])
        && (host == "localhost"
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback()))
}

/// Writes one journal line for a refused login, naming the check and nothing the request sent.
fn journal_login_refusal(check: LoginCheck) {
    let line = format!("universal-exports: login refused: {}", check.name());
    #[cfg(test)]
    JOURNALED.lock().unwrap().push(line.clone());
    tracing::info!("{line}");
}

/// What the tests read back of the journal.
#[cfg(test)]
static JOURNALED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// [`require_origin`] for a login route: a refusal is journaled with the failing check.
fn require_login_origin(gateway: &Gateway, headers: &HeaderMap) -> Result<(), ApiError> {
    origin_check(gateway, headers).map_err(|check| {
        journal_login_refusal(check);
        ApiError::forbidden()
    })
}

fn bearer(headers: &HeaderMap) -> Result<&str, ApiError> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| !value.is_empty())
        .ok_or_else(ApiError::unauthorized)
}

fn attach_cookie(cookie: &str) -> Option<&str> {
    named_cookie(cookie, "ai6_attach")
}

fn named_cookie<'a>(cookie: &'a str, wanted: &str) -> Option<&'a str> {
    cookie.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        (name == wanted && !value.is_empty()).then_some(value)
    })
}

/// The cookie that resumes a sign-in; only `resume` and `logout` read it.
const SESSION_COOKIE: &str = "__Secure-ai6_session";

/// The session cookie's value, when exactly one cookie of that name came. A client speaking
/// HTTP/2 may split `Cookie` over several headers; two of the name (one planted from a sibling
/// subdomain beside the real one) count as none, since which is the person's cannot be told.
fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    let mut named = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookie| cookie.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, value)| value);
    let only = named.next()?;
    if named.next().is_some() {
        return None;
    }
    Some(only).filter(|value| !value.is_empty())
}

fn session_cookie_header(value: &str, max_age: u64) -> Result<HeaderValue, ApiError> {
    HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}={value}; Path=/v1/auth; HttpOnly; Secure; SameSite=Strict; \
         Max-Age={max_age}"
    ))
    .map_err(|_| ApiError::internal())
}

/// Tells the browser to drop the cookie.
fn ended_cookie() -> Result<HeaderValue, ApiError> {
    session_cookie_header("", 0)
}

struct ApiError {
    status: StatusCode,
    message: std::borrow::Cow<'static, str>,
    retry_after_seconds: Option<u64>,
    /// The word of `coqui_access_signin::Refusal` a sign-in refusal carries beside its status
    /// and text.
    reason: Option<Refusal>,
}

impl ApiError {
    /// A 400 that says what was wrong with the request.
    fn invalid(message: String) -> Self {
        Self::refused(StatusCode::BAD_REQUEST, message)
    }

    /// A refusal with `status` that says why.
    fn refused(status: StatusCode, message: String) -> Self {
        Self {
            status,
            message: std::borrow::Cow::Owned(message),
            retry_after_seconds: None,
            reason: None,
        }
    }

    fn payload_too_large() -> Self {
        Self {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            message: std::borrow::Cow::Borrowed("request body is too large"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    fn not_found() -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: std::borrow::Cow::Borrowed("resource is not available"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    fn bad_request() -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: std::borrow::Cow::Borrowed("request is invalid"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    fn unauthorized() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: std::borrow::Cow::Borrowed("authentication is required"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    fn forbidden() -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            message: std::borrow::Cow::Borrowed("request is not authorized"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: std::borrow::Cow::Borrowed("gateway operation failed"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    fn unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: std::borrow::Cow::Borrowed("user access providers are unavailable"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    /// The gateway has no room to check a password just now: not a refusal of the person, so no
    /// try is counted. Answered as unavailable, with a short time to try again.
    fn busy(wait: Duration) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: std::borrow::Cow::Borrowed(
                "the gateway is busy checking passwords; try again",
            ),
            retry_after_seconds: Some(wait.as_secs().max(1)),
            reason: Some(Refusal::Unavailable),
        }
    }

    fn too_many_attempts(wait: Duration) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            message: std::borrow::Cow::Borrowed("too many login attempts; try again later"),
            retry_after_seconds: Some(wait.as_secs().max(1)),
            reason: None,
        }
    }

    /// The waiting sign-in a request names is gone: it never was, its time or its tries are up,
    /// or its person has left. Answered as an unauthorized request, with the word that says so.
    fn ended() -> Self {
        Self::unauthorized().reasoned(Refusal::Ended)
    }

    /// This refusal with `reason` as the word beside its status and text.
    fn reasoned(mut self, reason: Refusal) -> Self {
        self.reason = Some(reason);
        self
    }

    /// This refusal of a sign-in with the word its status says, where none was given: `failed`
    /// for an unauthorized request, whatever was wrong with it, so that a wrong password, a wrong
    /// code, an unknown name and somebody else's credential read alike.
    fn in_sign_in(mut self) -> Self {
        if self.reason.is_none() {
            self.reason = match self.status {
                StatusCode::UNAUTHORIZED => Some(Refusal::Failed),
                StatusCode::TOO_MANY_REQUESTS => Some(Refusal::TooManyAttempts),
                StatusCode::SERVICE_UNAVAILABLE => Some(Refusal::Unavailable),
                _ => None,
            };
        }
        self
    }
}

impl From<GatewayError> for ApiError {
    fn from(error: GatewayError) -> Self {
        let status = match error {
            GatewayError::Unauthorized | GatewayError::InvalidCredential => {
                StatusCode::UNAUTHORIZED
            }
            GatewayError::Forbidden => StatusCode::FORBIDDEN,
            GatewayError::NotFound => StatusCode::NOT_FOUND,
            GatewayError::Conflict | GatewayError::Backpressure | GatewayError::NoStation => {
                StatusCode::CONFLICT
            }
            GatewayError::StationAway | GatewayError::RelayUnavailable => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            GatewayError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            GatewayError::InvalidFrame | GatewayError::InvalidConfiguration => {
                StatusCode::BAD_REQUEST
            }
        };
        // What was refused, in the words the error has: a person reads it in the bell.
        let message = match error {
            GatewayError::NotFound => std::borrow::Cow::Borrowed(
                "not found: no Station lists the Operation, or the Mission, Run or Station is not registered",
            ),
            other => std::borrow::Cow::Owned(other.to_string()),
        };
        Self {
            status,
            message,
            retry_after_seconds: None,
            reason: None,
        }
    }
}

/// A refusal of a sign-in as its page reads it: the text, and the word of what happened.
#[derive(Serialize)]
struct RefusedSignIn<'a> {
    error: &'a str,
    reason: &'static str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = match self.reason {
            Some(reason) => (
                self.status,
                Json(RefusedSignIn {
                    error: &self.message,
                    reason: reason.as_str(),
                }),
            )
                .into_response(),
            None => (self.status, self.message).into_response(),
        };
        if let Some(seconds) = self.retry_after_seconds {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}

fn prune_expired(inner: &mut Inner) {
    let now = Instant::now();
    inner.attach_tokens.retain(|_, timed| timed.expires > now);
    inner
        .connection_tickets
        .retain(|_, timed| timed.expires > now);
    for run in inner.runs.values_mut() {
        if run.lease.as_ref().is_some_and(|lease| lease.expires <= now) {
            run.lease = None;
        }
    }
}

/// The login limits with the tries one address may make at an attach route in a minute: every
/// attach counts, a right one too, so they are not held against an address for a sign-in's window.
fn attach_limits(limits: &LoginLimits, tries: u64) -> LoginLimits {
    let mut attach = limits.clone();
    attach.tries.window_s = throttle::ASKED_WINDOW_S;
    attach.tries.per_address = u32::try_from(tries).unwrap_or(u32::MAX).max(1);
    attach
}

fn pending_credential_capacity(config: &GatewayConfig) -> usize {
    config
        .limits
        .max_runs
        .saturating_mul(config.limits.max_clients_per_run)
        .clamp(16, 65_536)
}

fn client_slots_or_max(limits: GatewayLimits) -> usize {
    limits.max_runs.saturating_mul(limits.max_clients_per_run)
}

fn validate_input_frame(run_id: &RunId, frame: &[u8]) -> Result<u64, GatewayError> {
    let template = TerminalData::new(run_id.clone(), 1, TerminalDirection::Input, Vec::new())
        .map_err(|_| GatewayError::InvalidFrame)?;
    let resize_template =
        TerminalResize::new(run_id.clone(), 1, 80, 24).map_err(|_| GatewayError::InvalidFrame)?;
    let (terminal_schema, _) =
        terminal_frames(&template).map_err(|_| GatewayError::InvalidFrame)?;
    let (resize_schema, _) =
        resize_frames(&resize_template).map_err(|_| GatewayError::InvalidFrame)?;
    let mut receiver = FrameReceiver::new();
    receiver
        .accept(&terminal_schema)
        .map_err(|_| GatewayError::InvalidFrame)?;
    receiver
        .accept(&resize_schema)
        .map_err(|_| GatewayError::InvalidFrame)?;
    match receiver
        .accept(frame)
        .map_err(|_| GatewayError::InvalidFrame)?
        .ok_or(GatewayError::InvalidFrame)?
    {
        IncomingFrame::Terminal(data)
            if data.run_id() == run_id
                && data.direction() == TerminalDirection::Input
                && data.sequence() > 0 =>
        {
            Ok(data.sequence())
        }
        IncomingFrame::Resize(resize) if resize.run_id() == run_id && resize.sequence() > 0 => {
            Ok(resize.sequence())
        }
        IncomingFrame::Terminal(_) | IncomingFrame::Resize(_) => Err(GatewayError::Forbidden),
        IncomingFrame::Lifecycle(_)
        | IncomingFrame::Control(_)
        | IncomingFrame::Gap(_)
        | IncomingFrame::Closed(_) => Err(GatewayError::InvalidFrame),
    }
}

fn validate_lifecycle_value(
    value: &guatiao::Value,
    operation_id: &OperationId,
    mission_id: &MissionId,
    run_id: &RunId,
    expected_sequence: u64,
) -> Result<(), GatewayError> {
    let map: &Map = value.try_as_ref().ok_or(GatewayError::InvalidFrame)?;
    let station = read_text(map, "operation_id")?;
    let mission = read_text(map, "mission_id")?;
    let run = read_text(map, "run_id")?;
    let state = read_text(map, "state")?;
    let sequence = read_sequence(map)?;
    if station != operation_id.as_str()
        || mission != mission_id.as_str()
        || run != run_id.as_str()
        || ai6_diptel::from_word::<RunState>(state).is_none()
        || sequence != expected_sequence
    {
        return Err(GatewayError::Forbidden);
    }
    Ok(())
}

/// The schema and value of a gap, when a sequence lies between `after` and `before`.
fn gap_between(
    run_id: &RunId,
    after: u64,
    before: u64,
) -> Result<Option<[Vec<u8>; 2]>, GatewayError> {
    let Ok(gap) = ai6_diptel::TerminalGap::new(run_id.clone(), after, before) else {
        return Ok(None);
    };
    let (schema, value) = ai6_diptel::gap_frames(&gap).map_err(|_| GatewayError::InvalidFrame)?;
    Ok(Some([schema, value]))
}

fn validate_terminal_output(
    value: &guatiao::Value,
    run_id: &RunId,
    expected_sequence: u64,
    max_frame_bytes: usize,
) -> Result<(), GatewayError> {
    let map: &Map = value.try_as_ref().ok_or(GatewayError::InvalidFrame)?;
    let run = read_text(map, "run_id")?;
    let direction = read_text(map, "direction")?;
    let sequence = read_sequence(map)?;
    let bytes: &[u8] = map
        .required("bytes")
        .map_err(|_| GatewayError::InvalidFrame)?
        .try_into()
        .map_err(|_| GatewayError::InvalidFrame)?;
    if run != run_id.as_str() || direction != "output" || sequence != expected_sequence {
        return Err(GatewayError::Forbidden);
    }
    if bytes.len() > max_frame_bytes {
        return Err(GatewayError::TooLarge);
    }
    Ok(())
}

fn read_text<'a>(map: &'a Map, key: &str) -> Result<&'a str, GatewayError> {
    <&str>::try_from(map.required(key).map_err(|_| GatewayError::InvalidFrame)?)
        .map_err(|_| GatewayError::InvalidFrame)
}

fn read_sequence(map: &Map) -> Result<u64, GatewayError> {
    u64::try_from(
        map.required("sequence")
            .map_err(|_| GatewayError::InvalidFrame)?,
    )
    .map_err(|_| GatewayError::InvalidFrame)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROXY_TEST_SECRET: &str = "proxy-secret-that-is-long-enough-for-tests";
    use ai6::{FileRegistry, RoleAuthorizer};
    use ai6_diptel::{
        LifecycleEvent, RunState, TerminalData, TerminalDirection, TerminalResize,
        lifecycle_frames, resize_frames, terminal_frames,
    };
    use guatiao::library::ProviderError;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    pub(super) fn test_limits() -> GatewayLimits {
        GatewayLimits {
            max_runs: 4,
            max_clients_per_run: 3,
            scrollback_events: 2,
            max_frame_bytes: 1024,
            max_input_frames_per_second: 20,
            input_queue_capacity: 2,
            fanout_capacity: 2,
            ..GatewayLimits::default()
        }
    }

    fn gateway() -> Gateway {
        Gateway::new(
            GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                test_limits(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
        )
    }

    async fn register(gateway: &Gateway) -> (OperationId, MissionId, RunId) {
        let station = OperationId::new("station-a").unwrap();
        let mission = MissionId::new("mission-a").unwrap();
        let run = RunId::new("provider-id-a").unwrap();
        gateway
            .register_run(
                "m-token-that-is-long-enough-for-testing",
                station.clone(),
                mission.clone(),
                run.clone(),
            )
            .await
            .unwrap();
        (station, mission, run)
    }

    async fn grant(gateway: &Gateway, mode: AttachMode) -> String {
        let (station, mission, run) = register(gateway).await;
        gateway
            .issue_attach_token(
                "m-token-that-is-long-enough-for-testing",
                AttachGrant {
                    operation_id: station,
                    mission_id: mission,
                    run_id: run,
                    mode,
                },
            )
            .await
            .unwrap()
    }

    fn output(run: &RunId, sequence: u64) -> (Vec<u8>, Vec<u8>) {
        let event = TerminalData::new(
            run.clone(),
            sequence,
            TerminalDirection::Output,
            vec![0xff, sequence as u8],
        )
        .unwrap();
        terminal_frames(&event).unwrap()
    }

    #[tokio::test]
    async fn typed_m_publisher_encodes_failed_state_and_binary_terminal_output() {
        let gateway = gateway();
        let (station, mission, run) = register(&gateway).await;
        assert_eq!(gateway.board_runs().await[0].updated_at, None);
        gateway
            .publish_lifecycle(
                "m-token-that-is-long-enough-for-testing",
                LifecycleEvent {
                    operation_id: station,
                    mission_id: mission,
                    run_id: run.clone(),
                    state: RunState::Failed,
                    reason: None,
                    sequence: 1,
                },
            )
            .await
            .unwrap();
        let board = gateway.board_runs().await;
        assert_eq!(board[0].state.as_deref(), Some("failed"));
        assert!(board[0].updated_at.is_some_and(|at| at > 0.0));
        gateway
            .publish_terminal_output(
                "m-token-that-is-long-enough-for-testing",
                run.clone(),
                2,
                vec![0xff, 0x00, 0x80],
            )
            .await
            .unwrap();

        let token = grant(&gateway, AttachMode::Read).await;
        let ticket = gateway.exchange_attach_token(&token).await.unwrap();
        let attachment = gateway.attach(&run, &ticket, 0).await.unwrap();
        assert_eq!(attachment.replay.len(), 4);
        let mut receiver = guatiao::value::wire::channel::Receiver::new();
        for frame in &attachment.replay {
            match receiver.accept(frame).unwrap() {
                guatiao::value::wire::channel::Received::Value { channel: 1, value } => {
                    let map: &Map = value.try_as_ref().unwrap();
                    assert_eq!(read_text(map, "state").unwrap(), "failed");
                    assert_eq!(read_text(map, "mission_id").unwrap(), "mission-a");
                }
                guatiao::value::wire::channel::Received::Value { channel: 2, value } => {
                    let map: &Map = value.try_as_ref().unwrap();
                    let bytes: &[u8] = map.required("bytes").unwrap().try_into().unwrap();
                    assert_eq!(bytes, [0xff, 0x00, 0x80]);
                }
                _ => {}
            }
        }
    }

    /// The gaps in `frames`, as (after, before), and the sequences of its other values, in order.
    fn gaps_and_values(frames: &[Vec<u8>]) -> (Vec<(u64, u64)>, Vec<u64>) {
        let mut receiver = FrameReceiver::new();
        let (mut gaps, mut values) = (Vec::new(), Vec::new());
        for frame in frames {
            match receiver.accept(frame).unwrap() {
                Some(IncomingFrame::Gap(gap)) => {
                    gaps.push((gap.after(), gap.before()));
                    // Where it falls: nothing older follows.
                    values.push(gap.before() * 1000);
                }
                Some(IncomingFrame::Terminal(data)) => values.push(data.sequence()),
                _ => {}
            }
        }
        (gaps, values)
    }

    /// Publishes output at each of `sequences`, then attaches after `after`.
    async fn attach_after(
        gateway: &Gateway,
        run: &RunId,
        sequences: &[u64],
        after: u64,
    ) -> Attachment {
        let token = "m-token-that-is-long-enough-for-testing";
        for sequence in sequences {
            gateway
                .publish_terminal_output(token, run.clone(), *sequence, vec![1])
                .await
                .unwrap();
        }
        let grant = grant(gateway, AttachMode::Read).await;
        let ticket = gateway.exchange_attach_token(&grant).await.unwrap();
        gateway.attach(run, &ticket, after).await.unwrap()
    }

    /// The step a password sign-in of Alice's passed.
    fn password_steps() -> Vec<SignInFactor> {
        vec![SignInFactor::try_new("password", None, Some("alice-id".to_owned())).unwrap()]
    }

    struct OneAccount;

    impl Authenticator for OneAccount {
        fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
            Ok(
                if attempt.name.as_deref() == Some("alice")
                    && attempt.secret.as_deref() == Some("right")
                {
                    Verdict::Valid(Lookup {
                        by: "name".to_owned(),
                        value: "alice".to_owned(),
                        ..Default::default()
                    })
                } else {
                    Verdict::Invalid
                },
            )
        }
    }

    impl Directory for OneAccount {
        fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
            Ok((lookup.value == "alice").then(|| Person {
                id: "alice-id".to_owned(),
                name: "alice".to_owned(),
                ..Person::default()
            }))
        }
    }

    /// Alice, until `gone` is set: the directory answers for her no longer.
    pub(super) struct Leaving {
        pub(super) gone: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Authenticator for Leaving {
        fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
            OneAccount.authenticate(attempt)
        }
    }

    impl Directory for Leaving {
        fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
            if lookup.value == "bob" {
                return Ok(Some(Person {
                    id: "bob-id".to_owned(),
                    name: "bob".to_owned(),
                    ..Person::default()
                }));
            }
            let known = ["alice", "alice-id"].contains(&lookup.value.as_str());
            Ok(
                (known && !self.gone.load(std::sync::atomic::Ordering::SeqCst)).then(|| Person {
                    id: "alice-id".to_owned(),
                    name: "alice".to_owned(),
                    ..Person::default()
                }),
            )
        }
    }

    /// A gateway under `change`d `[gateway]` limits, for what signing in and renewing do.
    struct Signing {
        base: String,
        registry: FileRegistry,
        gone: Arc<std::sync::atomic::AtomicBool>,
        server: tokio::task::JoinHandle<()>,
        _directory: crate::controls::tests::CaseDir,
    }

    impl Drop for Signing {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    #[test]
    fn the_gateway_s_own_limits_default_to_the_record_s() {
        let limits = GatewayLimits::default();
        assert_eq!(limits.max_runs, 16);
        assert_eq!(limits.max_clients_per_run, 12);
        assert_eq!(limits.scrollback_events, 64);
        assert_eq!(limits.max_frame_bytes, 256 * 1024);
        assert_eq!(limits.max_input_frames_per_second, 40);
        assert_eq!(limits.input_queue_capacity, 64);
        assert_eq!(limits.fanout_capacity, 8);
        assert_eq!(
            limits.buffer_budget_bytes,
            ai6::Limit::at(512 * 1024 * 1024)
        );
        assert_eq!(limits.client_slots, ai6::Limit::at(100_000));
        assert_eq!(limits.socket_buffer_bytes, 256 * 1024);
        assert_eq!(limits.station_token_min_bytes, 32);
        assert_eq!(limits.origin_bytes, ai6::Limit::at(2048));
        let login = LoginLimits::default();
        assert_eq!(login.name_bytes, 64);
        assert_eq!(login.tries.window_s, 900);
        // An attach counts whatever comes of it, so an address gets its tries back in a minute.
        let attach = attach_limits(&login, 60);
        assert_eq!((attach.tries.per_address, attach.tries.window_s), (60, 60));
    }

    impl Signing {
        async fn new(change: impl FnOnce(&mut ai6::UnexGatewayLimits)) -> Self {
            Self::built(change, LoginLimits::default(), |providers| providers).await
        }

        async fn built(
            change: impl FnOnce(&mut ai6::UnexGatewayLimits),
            login: LoginLimits,
            providers: impl FnOnce(AccessProviders) -> AccessProviders,
        ) -> Self {
            Self::started(change, login, providers, false).await
        }

        async fn started(
            change: impl FnOnce(&mut ai6::UnexGatewayLimits),
            login: LoginLimits,
            providers: impl FnOnce(AccessProviders) -> AccessProviders,
            first_start: bool,
        ) -> Self {
            let mut limits = ai6::UnexLimits::default();
            // The idle limit is its own tests': the others judge renewal by the cap alone.
            limits.gateway.session_idle = TimeLimit::UNBOUNDED;
            change(&mut limits.gateway);
            let config = GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                test_limits(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap()
            .unex_limits(limits)
            .login_limits(login);
            let directory = crate::controls::tests::CaseDir::new();
            let registry = FileRegistry::open(directory.path());
            let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let people = Arc::new(Leaving { gone: gone.clone() });
            let gateway = Gateway::with_registry(config, Arc::new(registry.clone()))
                .access_providers(providers(AccessProviders::new(
                    people.clone(),
                    people,
                    Arc::new(RoleAuthorizer::default()),
                )))
                .first_start_sign_in(first_start);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let _ = axum::serve(
                    listener,
                    gateway
                        .router()
                        .into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await;
            });
            Self {
                base,
                registry,
                gone,
                server,
                _directory: directory,
            }
        }

        /// Signs in as Alice, naming the lifetime when `ttl_seconds` does.
        async fn login(&self, ttl_seconds: Option<u64>) -> reqwest::Response {
            let mut body = serde_json::json!({"name": "alice", "secret": "right"});
            if let Some(ttl_seconds) = ttl_seconds {
                body["ttl_seconds"] = ttl_seconds.into();
            }
            reqwest::Client::new()
                .post(format!("{}/v1/auth/login", self.base))
                .json(&body)
                .send()
                .await
                .unwrap()
        }

        async fn renew(&self, token: &str) -> reqwest::Response {
            reqwest::Client::new()
                .post(format!("{}/v1/auth/renew", self.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
        }

        /// A token of Alice's with these times, returning its value.
        fn token(&self, issued_at: f64, expires_at: f64) -> String {
            let token = new_secret();
            let record = AccessTokenRecord::try_builder(
                Uuid::new_v4().to_string(),
                access_token_digest(&token),
                "alice-id",
                issued_at,
                expires_at,
                None,
            )
            .unwrap()
            .factors(password_steps())
            .build();
            self.registry.store_access_token(&record).unwrap();
            token
        }

        async fn session(&self, token: &str) -> reqwest::Response {
            reqwest::Client::new()
                .get(format!("{}/v1/auth/session", self.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
        }

        /// A POST as the app's own page sends one.
        fn page_post(&self, path: &str) -> reqwest::RequestBuilder {
            reqwest::Client::new()
                .post(format!("{}{path}", self.base))
                .header(ORIGIN, "https://localhost")
                .header("x-forwarded-proto", "https")
        }

        /// Signs in as Alice from the app's page, returning the answer's body and the cookie as
        /// a browser would send it back.
        async fn web_login(&self) -> (serde_json::Value, String) {
            let response = self
                .page_post("/v1/auth/login")
                .json(&serde_json::json!({"name": "alice", "secret": "right"}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::CREATED);
            let cookie = set_cookie_of(&response)
                .expect("a web sign-in gets a cookie")
                .split(';')
                .next()
                .unwrap()
                .to_owned();
            (response.json().await.unwrap(), cookie)
        }

        async fn resume(&self, cookie: &str) -> reqwest::Response {
            self.page_post("/v1/auth/resume")
                .header(COOKIE, cookie)
                .send()
                .await
                .unwrap()
        }

        /// A session cookie of Alice's with these times, returning it as a browser sends it.
        fn cookie(&self, issued_at: f64, expires_at: f64) -> String {
            let value = new_secret();
            let record = AccessTokenRecord::try_builder(
                Uuid::new_v4().to_string(),
                session_cookie_digest(&value),
                "alice-id",
                issued_at,
                expires_at,
                None,
            )
            .unwrap()
            .factors(password_steps())
            .build()
            .into_session_cookie();
            self.registry.store_access_token(&record).unwrap();
            format!("{SESSION_COOKIE}={value}")
        }

        /// The record of a token value, while it stands.
        fn record_of(&self, token: &str) -> Option<AccessTokenRecord> {
            self.registry
                .find_access_token(&access_token_digest(token))
                .unwrap()
        }
    }

    /// The session cookie a response sets (its device cookie is `device_cookie_of`).
    fn set_cookie_of(response: &reqwest::Response) -> Option<String> {
        response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap().to_owned())
            .find(|cookie| cookie.starts_with("__Secure-ai6_session="))
    }

    /// Says the response tells the browser to drop the session cookie.
    fn assert_clears_cookie(response: &reqwest::Response) {
        let set = set_cookie_of(response).expect("the cookie is cleared");
        assert!(set.starts_with("__Secure-ai6_session=;"), "{set}");
        assert!(set.contains("Path=/v1/auth"), "{set}");
        assert!(set.contains("Max-Age=0"), "{set}");
    }

    /// What `POST /v1/station/first-start-access-tokens` answers `person` with the Station token.
    async fn first_start_token(signing: &Signing, person: &str) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!(
                "{}/v1/station/first-start-access-tokens",
                signing.base
            ))
            .bearer_auth("m-token-that-is-long-enough-for-testing")
            .json(&serde_json::json!({ "person_id": person }))
            .send()
            .await
            .unwrap()
    }

    fn cookies(lines: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for line in lines {
            headers.append(COOKIE, line.parse().unwrap());
        }
        headers
    }

    #[test]
    fn the_session_cookie_is_the_prefixed_one_and_only_when_it_came_once() {
        assert_eq!(
            session_cookie(&cookies(&["a=b; __Secure-ai6_session=one; c=d"])),
            Some("one")
        );
        // The old name is not read.
        assert_eq!(session_cookie(&cookies(&["ai6_session=old"])), None);
        // Two of the name, in one line or split over lines, count as none.
        assert_eq!(
            session_cookie(&cookies(&[
                "__Secure-ai6_session=planted; __Secure-ai6_session=real"
            ])),
            None
        );
        assert_eq!(
            session_cookie(&cookies(&[
                "__Secure-ai6_session=planted",
                "__Secure-ai6_session=real"
            ])),
            None
        );
        assert_eq!(session_cookie(&cookies(&["__Secure-ai6_session="])), None);
    }

    #[tokio::test]
    async fn a_web_login_sets_exactly_the_session_cookie_and_keeps_only_its_digest() {
        let signing = Signing::new(|gateway| gateway.session_max = TimeLimit::secs(7_200)).await;
        let response = signing
            .page_post("/v1/auth/login")
            .json(&serde_json::json!({"name": "alice", "secret": "right"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let set = set_cookie_of(&response).unwrap();
        let mut parts = set.split("; ");
        let (name, value) = parts.next().unwrap().split_once('=').unwrap();
        assert_eq!(name, "__Secure-ai6_session");
        assert_eq!(value.len(), secret::SECRET_CHARS, "{set}");
        assert_eq!(
            parts.collect::<Vec<_>>(),
            [
                "Path=/v1/auth",
                "HttpOnly",
                "Secure",
                "SameSite=Strict",
                "Max-Age=7200"
            ]
        );
        let body: serde_json::Value = response.json().await.unwrap();
        let token = body["token"].as_str().unwrap();
        assert_ne!(token, value);

        // Its record ends with the sign-in and holds only the digest, and the bearer names it.
        let record = signing
            .registry
            .find_session_cookie(&session_cookie_digest(value))
            .unwrap()
            .unwrap();
        assert!((record.expires_at() - (record.issued_at() + 7_200.0)).abs() < 1e-3);
        let bearer = signing.record_of(token).unwrap();
        assert_eq!(bearer.sign_in(), Some(record.token_id()));
        assert!((bearer.issued_at() - record.issued_at()).abs() < 1e-6);
        for entry in std::fs::read_dir(signing._directory.path().join("access-tokens")).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            assert!(!text.contains(value), "the value is never written");
        }

        // A client that is no browser, and a page that asks not to, get none.
        let api = signing.login(None).await;
        assert_eq!(api.status(), StatusCode::CREATED);
        assert!(set_cookie_of(&api).is_none());
        let api: serde_json::Value = api.json().await.unwrap();
        let bearer = signing.record_of(api["token"].as_str().unwrap()).unwrap();
        assert_eq!(bearer.sign_in(), None);
        let declined = signing
            .page_post("/v1/auth/login")
            .json(&serde_json::json!({
                "name": "alice", "secret": "right", "session_cookie": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(declined.status(), StatusCode::CREATED);
        assert!(set_cookie_of(&declined).is_none());

        // A failed sign-in gets none.
        let refused = signing
            .page_post("/v1/auth/login")
            .json(&serde_json::json!({"name": "alice", "secret": "wrong"}))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        assert!(set_cookie_of(&refused).is_none());
    }

    #[tokio::test]
    async fn with_the_setting_off_a_sign_in_lives_in_memory_alone() {
        for off in [
            Signing::new(|gateway| gateway.session_cookie = false).await,
            Signing::new(|gateway| gateway.session_max = TimeLimit::secs(0)).await,
        ] {
            let response = off
                .page_post("/v1/auth/login")
                .json(&serde_json::json!({"name": "alice", "secret": "right"}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::CREATED);
            assert!(set_cookie_of(&response).is_none());
            let body: serde_json::Value = response.json().await.unwrap();
            let token = body["token"].as_str().unwrap();
            assert_eq!(off.record_of(token).unwrap().sign_in(), None);

            // One from before the setting changed is refused and cleared.
            let now = unix_timestamp().ok().unwrap();
            let refused = off.resume(&off.cookie(now - 10.0, now + 3_600.0)).await;
            assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
            assert_clears_cookie(&refused);
        }
    }
}
