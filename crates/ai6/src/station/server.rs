//! Local daemon HTTP service.

#[cfg(feature = "publisher")]
mod account_sign_ins;
mod accounts;
mod agents;
#[cfg(test)]
mod ambient_login_tests;
mod assessing;
#[cfg(feature = "publisher")]
mod assistant;
mod attach;
mod bona_fides;
#[cfg(test)]
mod cable_reach_tests;
#[cfg(test)]
mod cable_wake_tests;
#[cfg(feature = "cables-mcp")]
mod cable_wakes;
mod cables;
#[cfg(feature = "cables-mcp")]
mod cables_mcp;
#[cfg(test)]
mod charge_tests;
mod charges;
mod check_in;
#[cfg(test)]
mod check_in_cost_tests;
mod checkouts;
mod compaction;
#[cfg(feature = "cables-mcp")]
mod compartments;
mod config;
mod contexts;
#[cfg(feature = "publisher")]
mod controls;
mod credentials;
mod ephemeral;
mod errors;
mod event_pump;
mod finish;
#[cfg(feature = "cables-mcp")]
mod green_ink;
mod harness;
mod head_of_station;
mod health;
#[cfg(all(feature = "publisher", feature = "host-node"))]
mod host_relay;
mod intake;
#[cfg(feature = "cables-mcp")]
mod issues;
mod last_words;
mod launch;
#[cfg(test)]
mod lease_tests;
mod leases;
mod ledger;
mod loadout_run;
mod logins;
mod mcp_server;
#[cfg(feature = "publisher")]
mod mcp_tools;
mod medical;
mod mission_resume;
mod mission_start;
mod missions;
mod model_checks;
mod models;
mod moved_requests;
#[cfg(all(test, unix, feature = "cables-mcp", feature = "host-node"))]
mod node_theater_tests;
mod observations;
mod overlay_desk;
#[cfg(test)]
mod overlay_tests;
#[cfg(feature = "publisher")]
mod pairing;
#[cfg(test)]
mod placement_tests;
mod placing;
#[cfg(test)]
mod policies_tests;
mod preflight;
mod promotion;
mod provided;
#[cfg(test)]
mod purged_tests;
mod reads;
mod recovery;
mod reload;
#[cfg(feature = "cables-mcp")]
mod reports;
mod resources;
mod retention;
mod review;
mod routes;
#[cfg(test)]
mod runner_build_tests;
#[cfg(test)]
mod runner_refusal_tests;
mod scheduler;
#[cfg(test)]
mod secret_prompt_tests;
mod secret_prompts;
#[cfg(all(test, feature = "cables-mcp"))]
mod secret_run_tests;
mod session_variables;
mod settings_report;
mod sharing;
mod sign_in;
#[cfg(feature = "publisher")]
mod source_reads;
mod standing;
#[cfg(test)]
mod start_cost_tests;
mod start_failures;
#[cfg(test)]
mod start_held_tests;
mod stewardship;
mod stopped;
#[cfg(test)]
mod stream_tests;
mod subtree_caps;
#[cfg(test)]
mod test_support;
#[cfg(feature = "cables-mcp")]
mod theater_links;
#[cfg(feature = "cables-mcp")]
mod theater_mcp;
mod trials;
mod turns;
mod unplaced;
mod usage_reads;
mod verdicts;
mod verification;
mod vetting;
mod web_run;
#[cfg(test)]
mod web_run_tests;
#[cfg(feature = "cables-mcp")]
mod window_delta;
mod window_limits;
#[cfg(test)]
mod window_outcome_tests;
mod workspace_notes;

pub use secret_prompts::{ActiveClaim, PromptRelay, PromptRelayBuilder, RelayError};

use crate::TimelineDetailKey;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LockResult, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::backoff::Backoff;
use crate::directorates::m::approvals::GREEN_INK_REASON;
use crate::directorates::m::config::{ConfigProvider, ConfigSnapshot, FileProvider};
use crate::directorates::m::cover::{CoverAudit, CoverReport};
use crate::directorates::m::identity::MAX_ID_BYTES;
use crate::directorates::m::limits::{
    DEFAULT_LIMIT_FALLBACK_SECS, OnLimit, lifts_at, parked_until,
};
use crate::directorates::m::mission::{
    Denial, LaunchManifest, Mission, MissionError, MissionState, MissionStore, RunHold,
};
use crate::directorates::m::placement::{
    self, Degradation, ExecutionMode, OperationPolicy, PlacementChoice, PlacementRequest,
    ResourceLimits, StationFacts,
};
use crate::directorates::m::roster;
use crate::directorates::m::roster::AgentRole;
use crate::directorates::m::roster::Roster;
use crate::directorates::m::theaters::{LOCAL_THEATER, Theater, TheaterAccess, Theaters};
use crate::directorates::m::vetting::content_digest;
use crate::directorates::medical::exposure::{ExposureGate, Restriction};
use crate::directorates::medical::quarantine::IncidentKind;
use crate::directorates::medical::usage::UsageTracker;
use crate::directorates::medical::watchdog::{Watchdog, WatchdogConfig};
use crate::directorates::q::outbound;
use crate::directorates::q::safehouse::{SafeHouseCheckpoint, SafeHouseReport, SafeHouseSpec};
use crate::directorates::q::terminal::{DEFAULT_TERMINAL, HarnessStdio, Terminal, TerminalBridge};
use crate::directorates::q::transport::TransportClient;
use crate::directorates::registry::backend::*;
use crate::directorates::registry::brief_data::LeaseMeta;
use crate::directorates::registry::cables::{
    CableDelivery, CableEndpoint, CableHeldDelivery, CablePrincipal, CableRelay, CableRelayError,
    CableRelease, CableScope, CableSendRequest, CableTarget,
};
use crate::directorates::registry::contexts::ContextOwner;
use crate::directorates::registry::mission_ids::new_uid;
use crate::directorates::registry::outcome::{Ended, MissionOutcome, TrialResult};
use crate::directorates::registry::runs::{
    BriefGeneration, NewRun, PromptRecord, RanLoadout, RanOn, RunEnd, RunEndKind, RunError,
    RunHistory, RunInput, RunRecord, RunResult, RunStart, RunStatus, RunUpdate,
};
use crate::directorates::registry::store::{
    AuditRecord, Brief, DEFAULT_LEASE, Lease, LeaseRecovery, StationRecord, record_audits_or_each,
};
use crate::directorates::registry::subtree::LeaseClaim;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::directorates::section_00::acp::{AcpRun, HandlerSpec};
use crate::directorates::section_00::agent::READ_CLEARANCE;
use crate::directorates::section_00::agent::{
    AgentResume, AgentStart, RunRecordQuery, provider_id,
};
use crate::station::egress;
use crate::station::limits::StationLimits;
use crate::station::plugins;
#[cfg(feature = "publisher")]
use crate::station::publisher::MissionPublication;
#[cfg(feature = "publisher")]
use crate::station::publisher::{self, Config as PublisherConfig, Publisher, RunTelemetry};
use crate::station::reach::ReachWatch;
use crate::station::runner::client::{RemoteRun, RunnerLink};
use crate::station::runner::{Launch, RunReport};
use crate::station::safehouse::SafeHouse;
use crate::station::sources::SourceDesk;
use crate::station::transports::Transports;
use crate::{MissionId, RunId};
use coqui_acp_provider::{
    AgentEvent, AgentMessage, AgentSession, CANCELLED_EVENT, DENIED_EVENT, LIMIT_EVENT,
};

use self::cables::*;
pub use self::check_in::*;
pub use self::config::*;
use self::errors::*;
use self::event_pump::*;
use self::finish::*;
use self::intake::*;
pub(super) use self::launch::*;
use self::leases::*;
pub(crate) use self::mission_resume::*;
use self::mission_start::*;
use self::missions::*;
pub(crate) use self::placing::*;
use self::reads::*;
use self::scheduler::*;
use self::start_failures::*;
#[cfg(test)]
use self::test_support::*;
use self::turns::*;
pub(super) use self::window_limits::*;

/// How often a wait looks whether the Station is stopping.
const STOP_CHECK: Duration = Duration::from_millis(250);

/// How long, in milliseconds, one read of a Run's events waits before its reader looks at what else
/// it was asked for.
const READ_SLICE_MS: i64 = 250;

/// Runs the daemon's local service listener.
///
/// The listener is private to the local host. User-facing Operation and Mission
/// operations belong to Universal Exports's authenticated API.
pub async fn serve<F>(address: SocketAddr, shutdown: F) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    serve_with_options(ServeConfig::new(address), shutdown).await
}

/// Runs the daemon with an explicit global concurrent Mission limit.
pub async fn serve_with_capacity<F>(
    address: SocketAddr,
    max_concurrent_missions: usize,
    shutdown: F,
) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    serve_with_options(
        ServeConfig::new(address).max_concurrent_missions(max_concurrent_missions),
        shutdown,
    )
    .await
}

/// Runs the daemon with Guatiao AgentHandler and Terminal libraries from `plugin_paths`.
pub async fn serve_with_plugins<F>(
    address: SocketAddr,
    plugin_paths: &[PathBuf],
    shutdown: F,
) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    serve_with_options(
        ServeConfig::new(address).plugin_paths(plugin_paths.iter().cloned()),
        shutdown,
    )
    .await
}

/// Runs the daemon with AgentHandler and Terminal libraries and a global Mission limit.
pub async fn serve_with_plugins_and_capacity<F>(
    address: SocketAddr,
    plugin_paths: &[PathBuf],
    max_concurrent_missions: usize,
    shutdown: F,
) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    serve_with_options(
        ServeConfig::new(address)
            .plugin_paths(plugin_paths.iter().cloned())
            .max_concurrent_missions(max_concurrent_missions),
        shutdown,
    )
    .await
}

/// Runs the daemon using the registered Operations and Agents from `config_dir`.
pub async fn serve_with_config_dir<F>(
    address: SocketAddr,
    plugin_paths: &[PathBuf],
    config_dir: &Path,
    shutdown: F,
) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    serve_with_options(
        ServeConfig::new(address)
            .plugin_paths(plugin_paths.iter().cloned())
            .config_dir(config_dir),
        shutdown,
    )
    .await
}

/// Runs the daemon from its roster/config directory with an explicit Mission limit.
pub async fn serve_with_config_dir_and_capacity<F>(
    address: SocketAddr,
    plugin_paths: &[PathBuf],
    config_dir: &Path,
    max_concurrent_missions: usize,
    shutdown: F,
) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    serve_with_options(
        ServeConfig::new(address)
            .plugin_paths(plugin_paths.iter().cloned())
            .config_dir(config_dir)
            .max_concurrent_missions(max_concurrent_missions),
        shutdown,
    )
    .await
}

/// Applies the provider's `station` record over what `config` was built with.
fn apply_runtime(
    config: &mut ServeConfig,
    runtime: &crate::directorates::m::config::StationRuntime,
) -> io::Result<()> {
    let mut parts = reload::RuntimeParts {
        station: std::mem::take(&mut config.station),
        watchdog: config.watchdog.clone(),
        capacity: config.max_concurrent_missions,
    };
    let applied = apply_runtime_parts(&mut parts, runtime);
    config.station = parts.station;
    config.watchdog = parts.watchdog;
    config.max_concurrent_missions = parts.capacity;
    applied
}

/// Applies a `station` record over `parts`, the Station's configuration without it.
fn apply_runtime_parts(
    parts: &mut reload::RuntimeParts,
    runtime: &crate::directorates::m::config::StationRuntime,
) -> io::Result<()> {
    use crate::directorates::m::config::StationRuntime;
    let seconds = StationRuntime::duration;
    if let Some(capacity) = runtime.max_concurrent_missions {
        parts.capacity = capacity;
    }
    let mut watchdog = parts.watchdog.clone();
    if let Some(timeout) = seconds(runtime.stall_timeout) {
        watchdog = watchdog.into_builder().stall_timeout(timeout).build();
    }
    if let Some(timeout) = seconds(runtime.loop_timeout) {
        watchdog = watchdog.into_builder().loop_timeout(timeout).build();
    }
    if let Some(lines) = runtime.loop_min_lines {
        watchdog = watchdog.into_builder().loop_min_lines(lines).build();
    }
    if let Some(after) = seconds(runtime.blocked_after) {
        watchdog = watchdog.into_builder().blocked_after(after).build();
    }
    if let Some(limit) = seconds(runtime.max_runtime) {
        watchdog = watchdog.into_builder().max_runtime(Some(limit)).build();
    }
    if let Some(history) = runtime.history {
        watchdog = watchdog.into_builder().history(history).build();
    }
    if let Some(normalize) = runtime.normalize_digits {
        watchdog = watchdog.into_builder().normalize_digits(normalize).build();
    }
    parts.watchdog = watchdog;
    if let Some(roles) = &runtime.roles {
        parts.station.roles = roles
            .iter()
            .filter_map(|role| match role.as_str() {
                "control" => Some(StationRole::Control),
                "execution" => Some(StationRole::Execution),
                _ => None,
            })
            .collect();
    }
    for (key, value) in &runtime.labels {
        parts.station.labels.insert(key.clone(), value.clone());
    }
    parts.station.assistant_tools_url = runtime.assistant_tools_url.clone();
    if let Some(terminal) = &runtime.terminal {
        parts.station.terminal = Some(terminal.clone());
    }
    if let Some(every) = seconds(runtime.resources_every) {
        parts.station.resources_every = every;
    }
    if let Some(every) = seconds(runtime.load_sample_every) {
        parts.station.load_sample_every = every;
    }
    if let Some(bytes) = runtime.partial_line_bytes {
        parts.watchdog = parts
            .watchdog
            .clone()
            .into_builder()
            .partial_line_bytes(bytes)
            .build();
    }
    parts.watchdog = parts
        .watchdog
        .clone()
        .into_builder()
        .csi_bytes(runtime.terminal_output.csi_bytes)
        .build();
    parts.station.limits = Arc::new(runtime.limits());
    parts.station.clone_missing_checkouts = runtime.ops.clone_missing;
    parts.station.checkout_clone_timeout = runtime.ops.clone_timeout.0;
    if let Some(caches) = &runtime.safe_house_caches {
        parts.station.hygiene = std::mem::take(&mut parts.station.hygiene)
            .into_builder()
            .caches(caches.clone())
            .map(|builder| builder.build())
            .map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("station.safe_house_caches: {error}"),
                )
            })?;
    }
    if let Some(age) = seconds(runtime.safe_house_cache_age) {
        parts.station.hygiene = std::mem::take(&mut parts.station.hygiene)
            .into_builder()
            .cache_age(age)
            .build();
    }
    Ok(())
}

fn recover_startup_missions(missions: &mut MissionStore) -> io::Result<BTreeSet<String>> {
    let pending = missions
        .list()
        .into_iter()
        .filter(|mission| mission.state == MissionState::Working)
        .map(|mission| mission.mission_id.to_string())
        .collect();
    missions
        .recover_working()
        .map_err(|error| io::Error::other(format!("Mission recovery: {error:?}")))?;
    Ok(pending)
}

/// Opens this host's sealing key in `dir` (made on first use) and publishes its public half for
/// `station`, as a serving Station does: how a command run on a host acts for its Station. A
/// certificate outside its dates is judged by `policy`, the effective policy of the program.
///
/// # Errors
///
/// When the key cannot be read or made, or the Registry cannot be written.
pub fn open_sealing_vault(
    dir: &std::path::Path,
    registry: &Arc<dyn RegistryBackend>,
    station: &str,
    policy: &crate::directorates::m::policies::PolicyHandle,
) -> io::Result<Arc<crate::directorates::q::sealing::Vault>> {
    logins::open_vault(dir, registry, station, policy)
}

/// Opens this host's existing sealing key in `dir` without creating or publishing keys, as
/// `ai6 secret-trust check` needs.
///
/// # Errors
///
/// When the sealing key does not exist or cannot be read, or when the marks or trust files fail to
/// open.
pub fn open_existing_sealing_vault(
    dir: &std::path::Path,
    registry: &Arc<dyn RegistryBackend>,
    station: &str,
) -> io::Result<Arc<crate::directorates::q::sealing::Vault>> {
    logins::open_existing_vault(dir, registry, station)
}

/// Runs the daemon with explicit configuration, including optional Universal Exports publication.
pub async fn serve_with_options<F>(mut config: ServeConfig, shutdown: F) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let config_dir = match config.config_dir.take() {
        Some(path) => path,
        None => crate::bootstrap::platform_config_dir().map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("AI6 configuration: {error}"),
            )
        })?,
    };
    let state_dir = config.station.state_dir()?;
    config.station.state_dir = Some(state_dir.clone());
    config.station.overlay_base = Some(config_dir.clone());
    let secrets_dir = config
        .secrets_dir
        .take()
        .unwrap_or_else(|| config_dir.join("secrets"));
    config.station.protected_paths.push(state_dir.clone());
    config.station.protected_paths.push(secrets_dir.clone());
    let config_source: Arc<dyn ConfigProvider> = match config.config_source.take() {
        Some(source) => source,
        None => Arc::new(FileProvider::new(&config_dir)),
    };
    let station_id = config
        .station_id
        .take()
        .unwrap_or_else(|| daemon_station_id(&state_dir));
    crate::directorates::registry::store::validate_station_id(&station_id)?;
    let snapshot = match config.config_read.take() {
        Some((station, snapshot)) if station == station_id => snapshot,
        _ => config_source.load_degraded(&station_id).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("AI6 configuration: {error}"),
            )
        })?,
    };
    reload::log_record_notes(&snapshot);
    let mut started = snapshot.clone();
    let runtime_base = reload::RuntimeParts {
        station: config.station.clone(),
        watchdog: config.watchdog.clone(),
        capacity: config.max_concurrent_missions,
    };
    apply_runtime(&mut config, &snapshot.settings.station)?;
    if config.station.roles.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a Station needs at least one role",
        ));
    }
    if config.max_concurrent_missions == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "max concurrent Missions must be greater than zero",
        ));
    }
    if config.station.headquarters_lease.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the Headquarters lease must be positive",
        ));
    }
    #[cfg(feature = "station-tls")]
    snapshot
        .settings
        .tls_policy()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    // What the program checks moments with: the policy of the stored record under the system
    // file's limits from here on, and the shipped `default` if those do not make one (the
    // evaluation below refuses the start then).
    let policy_handle = config.policy_handle.clone();
    if let Ok(install) = crate::directorates::m::policies::Install::shipped()
        && let Ok(effective) =
            crate::directorates::m::policies::PolicyLayers::new_setting_aside_held(
                install.clone(),
                config
                    .system_policies
                    .as_ref()
                    .map(|system| system.limits().clone()),
                snapshot.settings.policies.clone(),
            )
            .and_then(|(layers, _)| layers.effective())
    {
        policy_handle.set(Arc::new(effective));
    }
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    if let Some(peers) = &config.peers {
        peers.use_policy(policy_handle.clone());
    }
    let plugin_policy = match config.plugin_policy.take() {
        Some(policy) => policy,
        None => {
            let policy = plugins::PluginPolicy::builder(snapshot.settings.pins.clone())
                .pin_origins(snapshot.settings.pin_origins.clone())
                .work_dir(state_dir.join("plugins"));
            match config.plugin_profile {
                Some(profile) => policy.profile(profile),
                None => policy,
            }
            .build()
        }
    };
    let plugin_policy = plugin_policy
        .station_limits(config.station.limits())
        .into_builder()
        .policy_handle(policy_handle.clone())
        .build();
    if snapshot.settings.pins.is_some() || config.plugin_profile.is_some() {
        config.station.runner_pins = Some((plugin_policy.pins().clone(), plugin_policy.profile()));
    }
    let cable_config = snapshot.settings.cables.clone();
    let provider_loadouts = snapshot.settings.loadouts.clone();
    let mut roster = snapshot.roster;
    let extra_theaters = config.station.extra_theaters.clone();
    let mut theaters = snapshot.settings.theaters;
    for theater in std::mem::take(&mut config.station.extra_theaters) {
        theaters.insert(theater).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("AI6 Theaters: {error}"),
            )
        })?;
    }
    config.station.theaters = theaters;
    let loadouts_from_provider = !config.station.credentials.has_catalog();
    if loadouts_from_provider && provider_loadouts != Default::default() {
        config.station.credentials = std::mem::take(&mut config.station.credentials)
            .into_builder()
            .catalog(provider_loadouts)
            .build();
    }
    config.station.credentials = std::mem::take(&mut config.station.credentials)
        .into_builder()
        .secrets_dir(&secrets_dir)
        .default_account_homes(state_dir.join("accounts"))
        .build();
    CableEndpoint::try_new(
        "validation-agent".to_owned(),
        "validation-operation".to_owned(),
        None,
        station_id.clone(),
        None,
        None,
    )
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.to_string()))?;
    let mission_store = state_dir.join("missions.json");
    let mut missions = MissionStore::open(mission_store)?;
    let intake: Arc<dyn RegistryBackend> = match config.registry.take() {
        Some(registry) => registry,
        None => Arc::new(crate::directorates::registry::store::FileRegistry::open(
            state_dir.join("registry"),
        )),
    };
    // A Registry opens with the defaults; a record that says the same changes nothing, and one
    // that differs applies before the first request.
    if started.settings.registry != crate::directorates::m::config::RegistryRecord::default() {
        started.settings.registry.apply_to(intake.as_ref());
    }
    // An Agent has no loadout of its own now: the entry named for its codename is written into
    // the open work of that Agent, so what is running keeps its tools. Records only, and once:
    // the Registry keeps that it ran.
    {
        let empty = crate::directorates::q::LoadoutCatalog::default();
        let catalog = config.station.credentials.catalog().unwrap_or(&empty);
        let done = crate::directorates::q::loadout_migration::migrate(
            catalog,
            intake.as_ref(),
            &mut missions,
            config_source.as_ref(),
            &station_id,
        );
        if !done.is_empty() {
            tracing::info!(
                briefs = done.briefs,
                missions = done.missions,
                charges = done.charges,
                "loadouts named for an Agent were written into its open work"
            );
        }
    }
    let sealing_dir = config
        .station
        .sealing_dir
        .clone()
        .unwrap_or_else(|| state_dir.clone());
    // Without a key this Station serves everything but logins sealed to it, and says why.
    let mut node_checker: Option<Arc<dyn crate::directorates::registry::node_grants::Checker>> =
        None;
    match logins::open_vault(&sealing_dir, &intake, &station_id, &policy_handle) {
        Ok(vault) => {
            node_checker = Some(Arc::new(
                crate::directorates::registry::node_seal::VaultChecker(Arc::clone(&vault)),
            ));
            config.station.credentials.accounts.logins =
                std::mem::take(&mut config.station.credentials.accounts.logins)
                    .into_builder()
                    .vault(vault)
                    .account_reader(Arc::new(logins::ClaudeAccountReader::default()))
                    .build();
        }
        Err(error) => tracing::warn!(%error, "this Station has no sealing key"),
    }
    let provider_configs = config.station.limits().providers.clone();
    let mut nodes = crate::station::node::theater::RegistryNodes::new(
        Arc::clone(&intake),
        station_id.clone(),
        state_dir.clone(),
    )
    .with_life(config.station.limits().node.refresh.0)
    .with_command_audit_bytes(config.station.limits().node.command_audit_bytes as usize)
    .through(config.station.node_links.clone());
    if let Some(checker) = node_checker {
        nodes = nodes.checked_by(checker);
    }
    let plugins = Arc::new(
        plugin_policy
            .scan(&config.plugin_paths)
            .provider_configs(provider_configs)
            .station_nodes(Arc::new(nodes)),
    );
    config.station.credentials.serve_records(&plugins);
    plugins::log_scan_details(plugins.scan_summary());
    // A fresh install is given an Agent for each harness found and the charges M and every
    // Station need, once, so one logged-in harness is all it takes.
    match crate::directorates::m::seeding::seed_first_start(
        config_source.as_ref(),
        &plugins.harnesses_found(),
    ) {
        Ok(seeded) if !seeded.is_empty() => {
            tracing::info!("first start: seeded {}", seeded.target());
            if let Err(error) = seeded.audit(intake.as_ref(), &station_id) {
                tracing::error!(%error, "the audit row of the first-start seeding was not written");
            }
            match config_source.load_degraded(&station_id) {
                Ok(reloaded) => {
                    started = reloaded.clone();
                    roster = reloaded.roster;
                }
                Err(error) => {
                    tracing::error!(%error, "the seeded configuration could not be read");
                }
            }
        }
        Ok(_) => {
            if roster.agent_ids().next().is_none() && !plugins.harnesses_found().is_empty() {
                tracing::info!(
                    "first start: a harness was found and no Agent is configured, and the configuration \
                     provider takes no changes (a directory), so none was seeded: add an Agent, or point \
                     `[provider] location` at a `sqlite:` file to have one written"
                );
            }
        }
        Err(error) => tracing::warn!(%error, "first-start seeding wrote nothing"),
    }
    for refused in config.station.credentials.check_providers(&plugins) {
        tracing::info!("{refused}");
    }
    let system_policies = config.system_policies.take();
    let bootstrap_keys = config.bootstrap_keys.take();
    let settings_report::Evaluation {
        effective: effective_policy,
        findings: initial_findings,
        dropped: initial_dropped,
    } = {
        let catalog = config.station.credentials.catalog();
        if let Some(words) = config
            .station
            .credentials
            .accounts
            .logins
            .vault()
            .and_then(|vault| vault.unset_words())
        {
            tracing::info!("ai6: {words}");
        }
        let sealing = config
            .station
            .credentials
            .accounts
            .logins
            .vault()
            .map_or_else(Default::default, |vault| vault.sealing_facts(unix_now()));
        let inline_pool_credentials = provided::inline_credential_facts(&plugins, catalog);
        let written_credentials = provided::written_credential_facts(
            &plugins,
            catalog,
            (&started.roster, &config.station.theaters),
        );
        let elevated = crate::station::elevation::is_elevated().unwrap_or(true);
        let input = settings_report::StationEvalInput {
            station_id: &station_id,
            snapshot: &started,
            effective_theaters: Some(&config.station.theaters),
            catalog,
            secrets_dir: Some(&secrets_dir),
            secrets: catalog
                .map(|catalog| provided::secret_facts(&plugins, catalog, Some(&secrets_dir))),
            elevated,
            sealing,
            inline_pool_credentials,
            written_credentials,
            bootstrap: bootstrap_keys.as_ref(),
            plugin_scan: Some(&plugins.scan_summary().policy_keys),
            system_limits: system_policies
                .as_ref()
                .map(crate::directorates::m::policies::SystemFile::limits),
        };
        settings_report::evaluate_with_notices(&input)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
    };
    if let Some(first) = initial_findings.refused().next() {
        for finding in initial_findings.refused() {
            tracing::error!("{}", finding.refusal_line());
        }
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            first.refusal_line(),
        ));
    }
    policy_handle.set(Arc::new(effective_policy.clone()));
    for notice in &initial_dropped {
        tracing::info!("ai6: {}", notice.line());
    }
    settings_report::log_finding_changes(
        &Default::default(),
        &initial_findings,
        settings_report::sealing_is_unset(&config.station),
    );
    // Each finding is an audit record, and all are written together: a Registry far away is asked
    // once, not once for each.
    let outside_policy: Vec<AuditRecord> = initial_findings
        .found
        .iter()
        .filter(|finding| finding.section == "facts" && finding.key.starts_with("sealing."))
        .map(|finding| AuditRecord {
            id: format!("secret-trust-outside-{}", uuid::Uuid::new_v4().simple()),
            actor: station_id.clone(),
            action: "secret.trust.outside_policy".to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{station_id}")),
            target: finding.line(),
            at: unix_now(),
        })
        .collect();
    record_audits_or_each(intake.as_ref(), &outside_policy);
    let startup_recovery = recover_startup_missions(&mut missions)?;
    trials::remove_orphans(&state_dir);
    let listener = TcpListener::bind(config.address).await.map_err(|error| {
        crate::station::second_install::listen_error(
            error,
            config.address,
            "[station] listen, or --listen",
        )
    })?;
    let handoff = config.station.node_handoff.clone();
    let node_limits = &config.station.limits().node;
    let (first_byte, silent) = (
        node_limits.first_byte_wait.0,
        usize::try_from(node_limits.first_byte_waiting).unwrap_or(usize::MAX),
    );
    #[cfg(feature = "publisher")]
    let publisher = {
        // A Station whose sealing trust pins a root proves itself to the gateway with its
        // certificate, and then sends no shared token (see `GatewayTrust`).
        let credential = config
            .station
            .credentials
            .accounts
            .logins
            .vault()
            .and_then(|vault| vault.station_credential());
        config
            .publisher
            .take()
            .map(|publisher| match credential {
                Some(credential) => publisher.credential(credential),
                None => publisher,
            })
            .map(|publisher| {
                publisher.link(
                    station_id.clone(),
                    state_dir.join(crate::station::private_files::LINK_IDENTITY_FILE),
                )
            })
            .map(|publisher| {
                Publisher::start(publisher.limits(config.station.limits().publisher.clone()))
            })
            .transpose()?
    };
    // Other Stations' nodes that keep a link to the same gateway are reached over this Station's.
    #[cfg(feature = "publisher")]
    if let Some(publisher) = &publisher {
        config
            .station
            .node_links
            .set_gateway(Arc::new(publisher.link_handle().clone()));
    }
    let roster = Arc::new(roster);
    let live_config = Arc::new(
        reload::LiveConfig::builder(
            config_source,
            &station_id,
            started,
            roster.clone(),
            loadouts_from_provider.then(|| config.station.credentials.shared_catalog()),
        )
        .runtime_base(runtime_base)
        .theaters(config.station.theaters.clone(), extra_theaters)
        .secrets_dir(secrets_dir.clone())
        .bootstrap_keys(bootstrap_keys)
        .system_policies(system_policies)
        .policy_handle(policy_handle.clone())
        .evaluated_policy(effective_policy, initial_findings, initial_dropped)
        .build(),
    );
    let missions = Arc::new(Mutex::new(missions));
    let runs = Arc::new(Mutex::new(BTreeMap::new()));
    let cable_live = live_config.clone();
    let cable_roster = roster.clone();
    let (lineage_live, lineage_roster) = (live_config.clone(), roster.clone());
    let (keeps_live, keeps_roster) = (live_config.clone(), roster.clone());
    let (resident_live, resident_roster, resident_site) =
        (live_config.clone(), roster.clone(), station_id.clone());
    let cable_missions = missions.clone();
    let cable_runs = runs.clone();
    let cable_site = station_id.clone();
    let (sender_rate, sender_burst, scope_rate, scope_burst) = cable_config.quota_limits();
    let (audit_registry, audit_station) = (intake.clone(), station_id.clone());
    let (person_registry, person_station) = (intake.clone(), station_id.clone());
    let cables = CableRelay::builder(
        intake.clone(),
        cable_config
            .policy()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?,
        move || {
            let roster = cable_live.roster().unwrap_or_else(|| cable_roster.clone());
            cable_endpoints(&roster, &cable_missions, &cable_runs, &cable_site)
        },
        cable_config.channels().clone(),
    )
    .lineage(move |operation| {
        let roster = lineage_live
            .roster()
            .unwrap_or_else(|| lineage_roster.clone());
        roster
            .lineage(operation)
            .into_iter()
            .map(str::to_owned)
            .collect()
    })
    .keeps(move |agent, own, operation| {
        let roster = keeps_live.roster().unwrap_or_else(|| keeps_roster.clone());
        cables_keeper(&roster, agent, own, operation)
    })
    .residents(move |target| {
        let roster = resident_live
            .roster()
            .unwrap_or_else(|| resident_roster.clone());
        cable_residents(&roster, &resident_site, target)
    })
    .audit_sink(move |record| {
        audit_refused_cable_for_person(audit_registry.as_ref(), &audit_station, record);
    })
    .durable_audit(move |record| {
        write_cable_audit(person_registry.as_ref(), &person_station, record)
    })
    .cross_operation(cable_config.cross_operation())
    .limits(
        cable_config.max_fanout(),
        sender_rate,
        sender_burst,
        scope_rate,
        scope_burst,
    )
    .and_then(|relay| relay.message_limits(cable_config.message_limits()))
    .map(|relay| relay.max_wait(cable_config.max_wait()).build())
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    let transports = Arc::new(
        Transports::build(&config.station.theaters, &plugins)
            .resources_every(config.station.resources_every)
            .limits(config.station.limits.clone()),
    );
    crate::station::resources::set_load_sample_every(config.station.load_sample_every);
    agents::log_retirements(&roster, Clock::system().now());
    let state = DaemonState {
        plugins,
        roster,
        config: live_config,
        intake,
        missions,
        runs,
        cables: Arc::new(cables),
        station_id,
        ledgers: Arc::default(),
        fenced_noted: Arc::default(),
        #[cfg(feature = "cables-mcp")]
        secret_runs: Default::default(),
        hub: Arc::new(attach::LocalHub::new(
            config.station.limits().attach.clone(),
        )),
        station: config.station,
        transports,
        starting: Arc::new(Mutex::new(BTreeSet::new())),
        max_concurrent_missions: config.max_concurrent_missions,
        watchdog: config.watchdog.clone(),
        retry_after: Arc::new(Mutex::new(BTreeMap::new())),
        startup_recovery: Arc::new(Mutex::new(startup_recovery)),
        events: Arc::new(Mutex::new(BTreeMap::new())),
        event_ready: Arc::new(Notify::new()),
        stopping: Arc::new(AtomicBool::new(false)),
        event_pumps: Arc::new(Mutex::new(Vec::new())),
        clock: Clock::system(),
        vetting: Default::default(),
        models: Default::default(),
        checkouts: Default::default(),
        usage_reads: Default::default(),
        failed_routes: Default::default(),
        capacity_seen: Default::default(),
        charges: Default::default(),
        #[cfg(feature = "publisher")]
        publisher,
    };
    #[cfg(feature = "cables-mcp")]
    state
        .cables
        .set_compartments(Arc::new(compartments::CableAnswers::new(state.clone())));
    settings_report::refresh(&state);
    let token_file = state_dir.join(API_TOKEN_FILE);
    let token = crate::station::runner::ensure_token_at(&token_file)?;
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    let peers: Peers = config.peers.take();
    #[cfg(not(all(feature = "daemon", feature = "station-tls")))]
    let peers: Peers = None;
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    if let Some(peers) = &peers {
        let _ = peers.apply(&state.station.limits().peers);
        state.config.follow_peers(peers.clone());
    }
    let app = api(state.clone(), token, Some(&token_file), peers.clone());
    let declaring = state.clone();
    let _ = tokio::task::spawn_blocking(move || {
        reload::declare(&declaring);
        logins::recover(&declaring);
        charges::area::heal_at_start(&declaring);
        restore_start_waits(&declaring);
    })
    .await;
    let scheduler = tokio::spawn(scheduler_loop(state.clone()));
    let reloading = reload::spawn(&state);
    #[cfg(feature = "publisher")]
    logins::take_orders(&state);
    #[cfg(feature = "publisher")]
    let controls = controls::spawn(&state)?;
    #[cfg(feature = "publisher")]
    let assistant = assistant::spawn(&state)?;
    #[cfg(feature = "publisher")]
    attach::link::spawn(&state)?;
    #[cfg(feature = "publisher")]
    source_reads::spawn(&state)?;
    #[cfg(feature = "publisher")]
    pairing::spawn(&state, peers.clone())?;
    #[cfg(all(feature = "publisher", feature = "host-node"))]
    host_relay::spawn(&state)?;
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    let peering = peers.map(|peers| {
        let stopped = state.stopping.clone();
        let rotating = tokio::spawn({
            let (peers, stopped) = (peers.clone(), stopped.clone());
            let (registry, station) = (state.intake.clone(), state.station_id.clone());
            peers.rotate_until(registry, station, move || stopped.load(Ordering::Acquire))
        });
        tokio::spawn(async move {
            let own = peers.id();
            let until = async move {
                while !stopped.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            };
            if let Err(error) = peers.serve(until).await {
                tracing::error!(%error, "the peer listener (Station {own}) stopped");
            }
            let _ = rotating.await;
        })
    });
    #[cfg(feature = "publisher")]
    mcp_tools::spawn(&state)?;
    let stopping = state.stopping.clone();
    let served = axum::serve(
        crate::station::node::shared_port::Shared::new(listener, handoff, first_byte, silent),
        app,
    )
    .with_graceful_shutdown(async move {
        shutdown.await;
        stopping.store(true, Ordering::Release);
    })
    .await;
    state.stopping.store(true, Ordering::Release);
    let shutdown_wait = state.station.limits().scheduler.shutdown_wait.0;
    let _ = tokio::time::timeout(shutdown_wait, scheduler).await;
    checkouts::stop_and_wait(&state, shutdown_wait).await;
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    if let Some(peering) = peering {
        let _ = tokio::time::timeout(shutdown_wait, peering).await;
    }
    if let Some(reloading) = reloading {
        let _ = tokio::time::timeout(shutdown_wait, reloading).await;
    }
    #[cfg(feature = "publisher")]
    if let Some(controls) = controls {
        let _ = tokio::time::timeout(shutdown_wait, controls).await;
    }
    #[cfg(feature = "publisher")]
    if let Some(assistant) = assistant {
        let _ = tokio::time::timeout(shutdown_wait, assistant).await;
    }
    let event_pumps = std::mem::take(
        &mut *state
            .event_pumps
            .lock()
            .map_err(|_| io::Error::other("event pump registry lock was poisoned"))?,
    );
    let drain = async move {
        for event_pump in event_pumps {
            let _ = event_pump.await;
        }
    };
    let _ = tokio::time::timeout(shutdown_wait, drain).await;
    let _ = tokio::time::timeout(shutdown_wait, charges::close_all(&state)).await;
    // What a Run that did not end in time had said is still held.
    let stopped = state.clone();
    let written = tokio::task::spawn_blocking(move || stopped.ledgers.write_all(&stopped));
    let _ = tokio::time::timeout(shutdown_wait, written).await;
    served.map_err(io::Error::other)
}

/// The file in the Station's state directory holding the token every `/internal` request
/// carries as `Authorization: Bearer TOKEN`, created on first start and readable only by the
/// Station's user. `ai6 api-token rotate` replaces it, and the running Station honors the new
/// token from its next request.
pub const API_TOKEN_FILE: &str = "api-token";

/// The Station API: `/healthz` open, every `/internal` route only with `token` as a bearer
/// token, whatever address the request comes from.
#[cfg(all(feature = "daemon", feature = "station-tls"))]
type Peers = Option<Arc<crate::station::pairing::PeerService>>;
#[cfg(not(all(feature = "daemon", feature = "station-tls")))]
type Peers = Option<std::convert::Infallible>;

fn api(
    state: DaemonState,
    token: String,
    token_file: Option<&std::path::Path>,
    peers: Peers,
) -> Router {
    let app = Router::new()
        .route("/internal/agent-handlers", get(list_agent_handlers))
        .route("/internal/agent-roles", get(list_agent_roles))
        .route("/internal/terminals", get(list_terminals))
        .route("/internal/plugins", get(plugin_scan_summary))
        .route("/internal/providers", get(list_providers))
        .route("/internal/intake/briefs", get(list_intake_briefs))
        .route(
            "/internal/missions",
            get(list_missions).post(create_mission),
        )
        .route(
            "/internal/missions/{mission_id}/state",
            axum::routing::post(transition_mission),
        )
        .route(
            "/internal/missions/{mission_id}/runs",
            axum::routing::post(attach_run),
        )
        .route(
            "/internal/missions/{mission_id}/start",
            axum::routing::post(start_mission),
        )
        .route(
            "/internal/missions/{mission_id}/resume",
            axum::routing::post(resume_mission),
        )
        .route(
            "/internal/missions/{mission_id}/interrupt",
            axum::routing::post(interrupt_mission),
        )
        .route(
            "/internal/missions/{mission_id}/messages",
            axum::routing::post(send_message),
        )
        .route(
            "/internal/missions/{mission_id}/cables",
            get(discover_cables).post(send_cable),
        )
        .route(
            "/internal/missions/{mission_id}/cables/{cable_id}/release",
            axum::routing::post(release_cable),
        )
        .route(
            "/internal/missions/{mission_id}/cables/{cable_id}/ack",
            axum::routing::post(acknowledge_cable),
        )
        .route(
            "/internal/missions/{mission_id}/cables/{cable_id}/reply",
            axum::routing::post(reply_cable),
        )
        .route(
            "/internal/missions/{mission_id}/events/next",
            get(next_event),
        );
    // What reads a Mission's data is audited before it answers: the actor is the API, whose bearer
    // token is shared, so the person-level trail is the gateway's.
    let audited = |template: &'static str| {
        axum::middleware::from_fn_with_state(
            (reload::Served(state.clone()), template),
            audit_internal_read,
        )
    };
    let reads = Router::new()
        .route(
            "/internal/missions/{mission_id}",
            get(get_mission).route_layer(audited("GET /internal/missions/{mission_id}")),
        )
        .route(
            "/internal/missions/{mission_id}/cables/inbox",
            get(cable_inbox)
                .route_layer(audited("GET /internal/missions/{mission_id}/cables/inbox")),
        )
        .route(
            "/internal/missions/{mission_id}/cables/held",
            get(held_cables)
                .route_layer(audited("GET /internal/missions/{mission_id}/cables/held")),
        );
    let app = app.merge(reads);
    #[cfg(feature = "publisher")]
    let app = app.route("/internal/publisher", get(publisher_health));
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    let app = match peers {
        Some(peers) => app.merge(crate::station::pairing::routes::routes(peers)),
        None => app,
    };
    #[cfg(not(all(feature = "daemon", feature = "station-tls")))]
    let _ = peers;
    let mut bearer = crate::station::runner::Bearer::new(token, &state.station.limits().api);
    if let Some(file) = token_file {
        bearer = bearer.following(file);
    }
    state.config.follow_api_drain(bearer.drain_handle());
    app.route_layer(axum::middleware::from_fn_with_state(
        bearer,
        crate::station::runner::authorize,
    ))
    .route("/healthz", get(|| async { "ok" }))
    .route("/ready", get(ready))
    .with_state(reload::Served(state))
}

#[derive(Clone)]
struct DaemonState {
    plugins: Arc<plugins::Plugins>,
    /// The roster this copy of the state runs; [`DaemonState::current`] takes up a reload.
    roster: Arc<Roster>,
    config: Arc<reload::LiveConfig>,
    intake: Arc<dyn RegistryBackend>,
    missions: Arc<Mutex<MissionStore>>,
    runs: Arc<Mutex<BTreeMap<String, AgentOperation>>>,
    cables: Arc<CableRelay>,
    station_id: String,
    station: StationConfig,
    transports: Arc<Transports>,
    #[cfg(feature = "publisher")]
    publisher: Option<Arc<Publisher>>,
    starting: Arc<Mutex<BTreeSet<String>>>,
    max_concurrent_missions: usize,
    watchdog: WatchdogConfig,
    retry_after: Arc<Mutex<BTreeMap<String, Instant>>>,
    startup_recovery: Arc<Mutex<BTreeSet<String>>>,
    events: Arc<Mutex<BTreeMap<String, VecDeque<AgentEvent>>>>,
    event_ready: Arc<Notify>,
    stopping: Arc<AtomicBool>,
    event_pumps: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
    clock: Clock,
    /// What Headquarters remembers between intake rounds about the briefs it vets.
    vetting: Arc<vetting::VettingDesk>,
    /// The models each account and route may use, as their handlers last said.
    models: Arc<models::ModelBoard>,
    /// Missing Operation checkouts this Station is cloning, or failed to clone.
    checkouts: Arc<checkouts::CheckoutDesk>,
    /// The readings of pool accounts' usage this Station keeps, and the one it is making of each.
    usage_reads: Arc<usage_reads::UsageReads>,
    /// Routes whose start failed for a queued Mission.
    failed_routes: Arc<routes::Failed>,
    /// The capacity this Station's settings last gave, kept for a round whose read fails.
    capacity_seen: Arc<Mutex<Option<usize>>>,
    /// The charges this Station runs.
    charges: Arc<charges::ChargeDesk>,
    /// The people attached to this Station's live Runs.
    hub: Arc<attach::LocalHub>,
    /// The Run ledgers this Station is writing.
    ledgers: Arc<ledger::LedgerBook>,
    /// The Run fences already written to a Mission's timeline as lost, so a check-in that meets
    /// the same refusal again does not write it again.
    fenced_noted: Arc<Mutex<BTreeSet<(String, u64)>>>,
    /// The Runs whose secret tools are open.
    #[cfg(feature = "cables-mcp")]
    secret_runs: Arc<secret_prompts::SecretRuns>,
}

impl DaemonState {
    /// How long a lease on a Mission's brief or Run lasts between renewals.
    fn mission_lease(&self) -> Duration {
        self.station.limits().scheduler.lease.0
    }

    /// How many Missions this Station runs at once: its Registry settings, else the default. A
    /// read that fails keeps what the last one gave, so one lost connection refuses nothing.
    fn mission_capacity(&self) -> usize {
        let read = match self.intake.station_settings(&self.station_id) {
            Ok(Some(settings)) => Ok(settings.max_concurrent_missions()),
            Ok(None) => Ok(self.max_concurrent_missions),
            Err(error) => Err(error),
        };
        let mut seen = self
            .capacity_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match read {
            Ok(capacity) => *seen = Some(capacity),
            Err(error) => {
                tracing::warn!(%error, "Station settings unavailable; keeping the last capacity")
            }
        }
        seen.unwrap_or(self.max_concurrent_missions)
    }

    /// When this Station and its Theaters take no new Missions: its Registry settings, else
    /// the defaults.
    fn resource_limits(&self) -> ResourceLimits {
        match self.intake.station_settings(&self.station_id) {
            Ok(Some(settings)) => settings.resource_limits(),
            _ => ResourceLimits::default(),
        }
    }
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |time| time.as_secs_f64())
}

/// The daemon's wall clock in Unix seconds, for parking and resuming. Tests substitute a
/// manual one so a quota reset needs no real waiting.
#[derive(Clone)]
struct Clock(Arc<dyn Fn() -> i64 + Send + Sync>);

impl Clock {
    fn system() -> Self {
        Self(Arc::new(|| unix_now() as i64))
    }

    fn now(&self) -> i64 {
        (self.0)()
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    pub(super) use super::test_support::shell_station;
    pub(super) use super::test_support::{
        DRIP_HOLDS, DRIP_INTERVAL, DRIP_TICKS, MockRun, RECORDED_MESSAGES, RECORDED_RESUMES,
        RECORDED_STARTS, SAFE_HOUSE_OPENS, control_only_state, limited_state, mission_state,
        plugins_of, recording_gateway, start_mission_by_id, start_test_runner, test_registry,
        test_state, ticks, wait_for_done, wait_for_publication, wait_for_state, wait_for_verifying,
        worker_check_in,
    };

    use super::*;

    /// Every `/internal` route needs the API token, from a loopback client as from any other;
    /// `/healthz` does not.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_station_api_refuses_a_request_without_its_token() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 1, 1);
        let token = "t".repeat(64);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let served = tokio::spawn(async move {
            axum::serve(listener, api(state, "t".repeat(64), None, None))
                .await
                .unwrap()
        });
        let calls = tokio::task::spawn_blocking(move || {
            // A fresh agent per call, retried when Windows aborts the loopback connection under
            // load: the status is what this test checks, not the transport.
            let status = |method: &str, path: &str, bearer: Option<&str>| {
                let mut attempts = 0;
                loop {
                    attempts += 1;
                    let agent: ureq::Agent = crate::http::agent(
                        ureq::config::Config::builder()
                            .http_status_as_error(false)
                            .build(),
                    );
                    let url = format!("http://{address}{path}");
                    let mut request = match method {
                        "GET" => agent.get(&url).force_send_body(),
                        _ => agent.post(&url),
                    };
                    if let Some(bearer) = bearer {
                        request = request.header("Authorization", &format!("Bearer {bearer}"));
                    }
                    match request.content_type("application/json").send("{}") {
                        Ok(response) => break response.status().as_u16(),
                        Err(ureq::Error::Io(error)) if attempts < 5 => {
                            eprintln!("{method} {path}: {error}; retrying");
                        }
                        Err(error) => panic!("{method} {path}: {error}"),
                    }
                }
            };
            let mut seen = Vec::new();
            for (method, path) in [
                ("GET", "/internal/missions"),
                ("POST", "/internal/missions"),
                ("POST", "/internal/missions/m-1/start"),
                ("POST", "/internal/missions/m-1/messages"),
                ("GET", "/internal/terminals"),
            ] {
                for bearer in [None, Some("wrong"), Some(&"t".repeat(63)[..])] {
                    seen.push((method, path, bearer.is_some(), status(method, path, bearer)));
                }
            }
            let allowed = status("GET", "/internal/terminals", Some(&token));
            let health = status("GET", "/healthz", None);
            let agent: ureq::Agent = crate::http::agent(
                ureq::config::Config::builder()
                    .http_status_as_error(false)
                    .build(),
            );
            let refused_body = agent
                .get(&format!("http://{address}/internal/terminals"))
                .force_send_body()
                .content_type("application/json")
                .send("{}")
                .unwrap()
                .body_mut()
                .read_to_string()
                .unwrap();
            (seen, allowed, health, refused_body)
        })
        .await
        .unwrap();
        served.abort();
        let (seen, allowed, health, refused_body) = calls;
        assert_eq!(
            refused_body,
            r#"{"error":"a valid bearer token is required"}"#
        );
        for (method, path, bearer, status) in seen {
            assert_eq!(status, 401, "{method} {path} with a bearer: {bearer}");
        }
        assert_eq!(allowed, 200);
        assert_eq!(health, 200);
    }
}
