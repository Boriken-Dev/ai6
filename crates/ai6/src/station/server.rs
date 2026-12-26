//! Local daemon HTTP service.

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
mod compaction;
#[cfg(feature = "cables-mcp")]
mod compartments;
mod config;
mod contexts;
#[cfg(feature = "publisher")]
mod controls;
mod credentials;
mod ephemeral;
mod event_pump;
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
mod launch;
#[cfg(test)]
mod lease_tests;
mod leases;
mod ledger;
mod loadout_run;
mod logins;
mod mcp_tools;
mod medical;
mod mission_resume;
mod mission_start;
mod missions;
mod model_checks;
mod models;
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
mod scheduler;
#[cfg(test)]
mod secret_prompt_tests;
mod secret_prompts;
#[cfg(all(test, feature = "cables-mcp"))]
mod secret_run_tests;
mod session_variables;
mod settings_report;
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
#[cfg(feature = "cables-mcp")]
mod theater_links;
#[cfg(feature = "cables-mcp")]
mod theater_mcp;
mod trials;
mod turns;
mod usage_reads;
mod verdicts;
mod verification;
mod vetting;
mod web_run;
#[cfg(test)]
mod web_run_tests;
#[cfg(feature = "cables-mcp")]
mod window_delta;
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
use crate::directorates::m::config::{ConfigProvider, FileProvider};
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
    CableDelivery, CableEndpoint, CableHeldDelivery, CablePrincipal, CableRelay, CableRelayBuilder,
    CableRelayError, CableRelease, CableScope, CableSendRequest, CableTarget,
};
use crate::directorates::registry::contexts::ContextOwner;
use crate::directorates::registry::mission_ids::new_uid;
use crate::directorates::registry::outcome::{Ended, MissionOutcome, TrialResult};
use crate::directorates::registry::runs::{
    BriefGeneration, NewRun, PromptRecord, RanLoadout, RanOn, RunEnd, RunEndKind, RunError,
    RunHistory, RunRecord, RunResult, RunStart, RunStatus, RunUpdate,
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
use self::event_pump::*;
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
use self::turns::*;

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
    let snapshot = config_source.load_degraded(&station_id).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("AI6 configuration: {error}"),
        )
    })?;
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
        let elevated = crate::station::elevation::is_elevated().unwrap_or(true);
        let input = settings_report::StationEvalInput {
            station_id: &station_id,
            snapshot: &started,
            effective_theaters: Some(&config.station.theaters),
            catalog,
            secrets_dir: Some(&secrets_dir),
            elevated,
            sealing,
            inline_pool_credentials,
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
    let listener = TcpListener::bind(config.address).await?;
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
    .map(CableRelayBuilder::build)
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
    })
    .await;
    let scheduler = tokio::spawn(scheduler_loop(state.clone()));
    let reloading = reload::spawn(&state);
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

/// Sent to a resumed Run so it carries on after its quota reset; a resumed
/// harness otherwise waits for input.
const LIMIT_RESET_MESSAGE: &str =
    "The provider usage limit has reset. Continue the task where you left off.";

/// Whether `event` is a limit the provider reports as following the work and not the account (a
/// context window): waiting for a reset, another account or another Agent meets it again, and only
/// a conversation that starts over, from what was kept of it, can go on.
pub(super) fn fills_the_window(event: &AgentEvent) -> bool {
    event.kind == LIMIT_EVENT && event.limit.as_ref().is_some_and(|hit| !hit.can_continue())
}

/// The turn a full context window ended for good: a failure that says why.
pub(super) fn failed_for_the_window(event: AgentEvent) -> AgentEvent {
    let said = event.text.as_deref().unwrap_or_default();
    AgentEvent {
        kind: "failed".to_owned(),
        text: Some(format!(
            "the conversation does not fit its model's context window, even carried into a fresh session: {said}"
        )),
        ..event
    }
}

/// A Run whose conversation filled its model's context window, shortened in its running session
/// (compacted, else cleared) and told to go on, as the first of the steps `[harness] compaction`
/// allows. `false` when the Station is set to start a fresh Run, or the session can do neither, and
/// the Run is closed for the Mission's fresh one.
fn shorten_for_window(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    tracker: &mut UsageTracker,
    notes: &recovery::Notes,
) -> bool {
    let mode = state.station.limits().harness.compaction;
    if mode == crate::station::limits::CompactionMode::Fresh {
        return false;
    }
    let Ok(guard) = run.lock() else {
        return false;
    };
    let mission = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned());
    let operation = mission
        .as_ref()
        .and_then(|mission| mission.operation_id.clone());
    let declared = state
        .runs
        .lock()
        .ok()
        .and_then(|runs| runs.get(mission_id).map(|run| run.handler_provider.clone()))
        .map_or_else(crate::SessionCommands::none, |handler| {
            compaction::declared(state, &handler, None)
        });
    let plan = compaction::Plan {
        declared: &declared,
        mode,
        size: None,
        limit: compaction_size(state, mission.as_ref()),
        pending_end: true,
        wait: state.station.limits().harness.compact_wait.get(),
    };
    let done = compaction::shorten(
        &**guard,
        &plan,
        |event| {
            if let Some(reported) = crate::directorates::medical::usage::spend_of(event) {
                medical::record_usage(state, mission_id, tracker, reported);
            }
        },
        || state.stopping.load(Ordering::Acquire),
    );
    let (step, says, sent) = match done {
        Ok(done) => {
            let text = if done.step == compaction::Step::Cleared {
                standing::after_clear(
                    "filled its model's context window",
                    &notes.lines(),
                    &mission.as_ref().map(Mission::task).unwrap_or_default(),
                )
            } else {
                "Your conversation was compacted to make room. Continue the task where you left off."
                    .to_owned()
            };
            let ledger_text = text.clone();
            let sent = guard.send_message(AgentMessage { text });
            if sent.is_ok() {
                state.ledgers.prompt(state, mission_id, None, &ledger_text);
            }
            (
                done.step,
                done.says(),
                sent.map_err(|error| error.to_string()),
            )
        }
        Err(refused) => {
            standing::note_shortened(
                state,
                (operation.as_deref(), mission_id),
                "compaction",
                compaction::Step::Fresh,
                compaction::says(compaction::Step::Fresh, None, None, &refused.reasons),
                None,
            );
            return false;
        }
    };
    standing::note_shortened(
        state,
        (operation.as_deref(), mission_id),
        "compaction",
        step,
        says,
        None,
    );
    if let Err(error) = sent {
        tracing::warn!(
            "Mission {mission_id:?}: the work was not resumed after {}: {error}",
            step.word()
        );
        return false;
    }
    true
}

/// The size at which the Mission's Agent's conversation compacts, for a compaction to be held to.
fn compaction_size(state: &DaemonState, mission: Option<&Mission>) -> Option<u64> {
    let mission = mission?;
    let agent = state
        .roster
        .agent(
            mission.operation_id.as_deref(),
            mission.agent_id.as_deref()?,
        )
        .ok()?;
    compaction::threshold(
        &state.station.limits().harness,
        compaction::smallest_cap(&agent),
    )
}

/// Whether a Mission whose Run filled its context window may start over in a fresh Run: it has an
/// Agent to run, and the Run is not already the fresh one a full window started.
fn can_compact(state: &DaemonState, mission_id: &str) -> bool {
    let has_agent = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| {
            missions
                .get(mission_id)
                .and_then(|mission| mission.agent_id.clone())
        })
        .is_some();
    let started_over = run_hold(state, mission_id)
        .and_then(|hold| state.intake.run(&hold.id).ok().flatten())
        .and_then(|record| record.predecessor)
        .and_then(|id| state.intake.run(&id).ok().flatten())
        .and_then(|before| before.result)
        .is_some_and(|result| result.reason.as_deref() == Some(RunResult::WINDOW_FULL));
    has_agent && !started_over
}

/// Ends a Run whose conversation filled its model's context window and queues the Mission again
/// for the same Agent as a fresh Run, which is given the brief and what the old Run last did. The
/// harness's own compaction, where it has one, has already had its chance. The turn is retried
/// once: a fresh Run that fills the window too fails ([`can_compact`]).
fn handle_full_window(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    event: AgentEvent,
) {
    let operation = state.runs.lock().ok().and_then(|mut runs| {
        if runs
            .get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, run))
        {
            runs.remove(mission_id)
                .inspect(|operation| operation.gate.close())
        } else {
            None
        }
    });
    let Some(operation) = operation else {
        return;
    };
    if let Ok(run) = operation.run.lock() {
        let _ = run.interrupt();
        let _ = run.close();
    }
    let agent = state.missions.lock().ok().and_then(|missions| {
        missions
            .get(mission_id)
            .and_then(|mission| mission.agent_id.clone())
    });
    if let Some(agent) = agent
        && hand_off_for(state, mission_id, agent, RunResult::WINDOW_FULL)
    {
        tracing::info!(
            "Mission {mission_id:?} filled its context window; starting a fresh Run with what it last did"
        );
        queue_event(state, mission_id, event);
    }
}

/// Stops a Run a provider limit ended, then parks the Mission until the quota resets or,
/// when the Operation asks for it and another qualified Agent is available, hands it to
/// that Agent as a new run. The safe house stays: either way the work continues in it.
fn handle_limit(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    event: AgentEvent,
) {
    let operation = state.runs.lock().ok().and_then(|mut runs| {
        if runs
            .get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, run))
        {
            runs.remove(mission_id)
                .inspect(|operation| operation.gate.close())
        } else {
            None
        }
    });
    let Some(operation) = operation else {
        return;
    };
    if let Ok(run) = operation.run.lock() {
        let _ = run.interrupt();
        let _ = run.close();
    }
    let Some(mission) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned())
    else {
        return;
    };
    let policy = mission
        .operation_id
        .as_deref()
        .and_then(|id| state.roster.operation(id).ok())
        .map_or(
            (OnLimit::default(), DEFAULT_LIMIT_FALLBACK_SECS),
            |operation| (operation.on_limit, operation.limit_fallback_secs),
        );
    let resets_at = event.limit.as_ref().and_then(|limit| limit.resets_at);
    let retry_after = event
        .limit
        .as_ref()
        .and_then(|limit| limit.retry_after)
        .map(|wait| wait.as_secs());
    let lifts = event
        .limit
        .as_ref()
        .and_then(|limit| lifts_at(state.clock.now(), limit));
    // A login the provider refused is no allowance to wait out: the account needs a person.
    let sign_in = event
        .limit
        .as_ref()
        .filter(|limit| crate::needs_sign_in(limit))
        .map(|limit| {
            limit
                .text
                .as_deref()
                .unwrap_or("the provider refused the login")
        });
    // The limited account is marked and freed whatever the policy.
    let (rotation, waits_on) = accounts::on_limit(state, &mission, lifts, policy.1, sign_in);

    if policy.0 == OnLimit::Rotate {
        match rotation {
            // Parked until now: the next scheduler pass resumes it on another account.
            accounts::Rotation::Resume => {
                let now = state.clock.now();
                if park_mission(state, mission_id, now) {
                    tracing::info!(
                        "Mission {mission_id:?} hit a provider limit; resuming its Run on another account"
                    );
                    queue_event(state, mission_id, event);
                    return;
                }
            }
            accounts::Rotation::Retry => {
                if let Some(agent) = mission.agent_id.clone()
                    && hand_off(state, mission_id, agent)
                {
                    tracing::info!(
                        "Mission {mission_id:?} hit a provider limit; trying again on another account"
                    );
                    queue_event(state, mission_id, event);
                    return;
                }
            }
            accounts::Rotation::Unpooled | accounts::Rotation::Wait => {}
        }
    }

    if policy.0 == OnLimit::Backup
        && let Some(agent) = backup_agent(state, &mission, &operation.handler_provider)
        && hand_off(state, mission_id, agent.id.clone())
    {
        tracing::info!(
            "Mission {mission_id:?} hit a provider limit; posting Agent {:?} as a new run",
            agent.id
        );
        queue_event(state, mission_id, event);
        return;
    }

    let grace = state
        .station
        .limits()
        .accounts
        .reset_grace
        .0
        .as_secs_f64()
        .ceil() as i64;
    let until = parked_until(state.clock.now(), resets_at, retry_after, policy.1, grace);
    if park_mission_on(state, mission_id, until, waits_on) {
        queue_event(state, mission_id, event);
    }
}

/// Queues an interrupted Mission again for `agent` as a new run and closes the run
/// it replaces; the next start records the replacement. Whether it was queued.
fn hand_off(state: &DaemonState, mission_id: &str, agent: String) -> bool {
    hand_off_for(state, mission_id, agent, RunResult::HANDED_OFF)
}

/// [`hand_off`], the replaced Run's result naming `reason`.
fn hand_off_for(state: &DaemonState, mission_id: &str, agent: String, reason: &str) -> bool {
    // Taken before the requeue: once queued, a scheduler pass may record the next run.
    let replaced = run_hold(state, mission_id);
    let handed_off = state
        .missions
        .lock()
        .ok()
        .is_some_and(|mut missions| missions.requeue_for(mission_id, agent).is_ok());
    if handed_off
        && let Some(hold) = replaced
        && let Err(error @ (RunError::Stale | RunError::HeldBy(_) | RunError::BriefMoved { .. })) =
            state.intake.update_run(
                &hold.id,
                &state.station_id,
                hold.fence,
                RunUpdate::default()
                    .result(RunResult::new(MissionState::Abandoned).reason(Some(reason.to_owned())))
                    .status(RunStatus::Ended),
            )
    {
        note_fenced(state, mission_id, &hold, "hand-off", &error);
    }
    handed_off
}

/// Parks a Mission until `until` (Unix seconds) and records it; whether it was parked.
fn park_mission(state: &DaemonState, mission_id: &str, until: i64) -> bool {
    park_mission_on(state, mission_id, until, None)
}

/// Parks as [`park_mission`], waiting on the pool account whose limit stopped the Mission when
/// it is given; parked again without one, a Mission keeps what it waits on.
fn park_mission_on(
    state: &DaemonState,
    mission_id: &str,
    until: i64,
    on: Option<crate::directorates::m::mission::ParkedOn>,
) -> bool {
    let parked = state
        .missions
        .lock()
        .ok()
        .is_some_and(|mut missions| missions.park_on(mission_id, until, on).is_ok());
    if parked {
        sync_run_record(state, mission_id);
        publish_lifecycle(state, mission_id, MissionState::Parked);
    }
    parked
}

/// The next qualified Agent whose handler is not the one that hit the limit.
fn backup_agent(
    state: &DaemonState,
    mission: &Mission,
    limited_handler: &str,
) -> Option<roster::Agent> {
    let handlers = available_handlers(state)
        .into_iter()
        .filter(|handler| handler != limited_handler)
        .collect::<Vec<_>>();
    agents::select(
        state,
        mission.operation_id.as_deref(),
        mission.role_id.as_deref(),
        &[],
        Some(&handlers),
        &[],
    )
    .ok()
}

fn is_terminal_state(state: MissionState) -> bool {
    matches!(
        state,
        MissionState::Done | MissionState::Failed | MissionState::Blown | MissionState::Abandoned
    )
}

struct FinishOutcome {
    cover_blown: bool,
    fail_on_blow: bool,
    failure: Option<String>,
    #[cfg(feature = "publisher")]
    telemetry: Option<Arc<RunTelemetry>>,
}

fn finish_operation(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    grader: Option<&crate::directorates::registry::trials::TrialGrader>,
) -> Option<FinishOutcome> {
    let operation = state.runs.lock().ok().and_then(|mut runs| {
        if runs
            .get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, run))
        {
            runs.remove(mission_id)
                .inspect(|operation| operation.gate.close())
        } else {
            None
        }
    });
    let operation = operation?;
    credentials::release(state, mission_id);
    if let Ok(run) = operation.run.lock() {
        let _ = run.close();
    }
    // The harness ended by itself: the runner has nothing of this Mission to stop, and a cancel
    // asked for later must not wait on it.
    if operation.runner.is_some()
        && let Ok(mut missions) = state.missions.lock()
        && let Some(mut manifest) = missions.operation(mission_id)
    {
        manifest.runner = None;
        let _ = missions.set_operation(mission_id, manifest);
    }

    let mut failure = None;
    let mut cover_blown = false;
    let mut fail_on_blow = false;
    if let Some(audit) = &operation.cover {
        fail_on_blow = audit.fail_on_blow;
        match audit_cover(
            state,
            mission_id,
            audit,
            operation.safe_house.as_ref(),
            operation.model.as_deref(),
        ) {
            Ok(blown) => cover_blown = blown,
            Err(error) => failure = Some(format!("cover audit failed: {error}")),
        }
    }

    if grader.is_some() {
        // The container is gone before its workspace is read, so nothing in it can change a
        // file between the check and the read, or outlive the grade.
        ephemeral::destroy_for_mission(state, mission_id, "its trial ended");
    }
    if let Some(safe_house) = operation.safe_house.filter(SafeHouse::is_isolated) {
        if let Some(grader) = grader {
            let passed = trials::grade(safe_house.path(), grader);
            if let Err(error) = state
                .missions
                .lock()
                .map_err(|_| "Mission book lock was poisoned".to_owned())
                .and_then(|mut missions| {
                    missions
                        .grade_trial(mission_id, passed)
                        .map_err(|error| format!("{error:?}"))
                })
            {
                failure = Some(format!("trial grade could not be persisted: {error}"));
            }
        }
        match safe_house.finish() {
            Ok(report) => {
                if let Ok(mut missions) = state.missions.lock() {
                    if let Err(error) = missions.set_safe_house(mission_id, report) {
                        failure.get_or_insert_with(|| {
                            format!("safe-house report could not be persisted: {error:?}")
                        });
                    }
                } else {
                    failure.get_or_insert_with(|| "Mission book lock was poisoned".to_owned());
                }
            }
            Err(error) => {
                failure.get_or_insert_with(|| format!("safe-house finalization failed: {error}"));
            }
        }
    }

    Some(FinishOutcome {
        cover_blown,
        fail_on_blow,
        failure,
        #[cfg(feature = "publisher")]
        telemetry: operation.telemetry,
    })
}

fn finish_trial_budget(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    if let Ok(harness) = run.lock() {
        let _ = harness.interrupt();
    }
    let finished = finish_operation(state, mission_id, run, None);
    publish_finished_event(
        state,
        mission_id,
        AgentEvent {
            kind: "failed".to_owned(),
            text: Some(
                "trial budget reached (tokens, turns or time), or the handler did not report usage"
                    .to_owned(),
            ),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        },
        finished,
    );
}

/// Checks the commits in `safe_house` against the Operation's cover policy and keeps the report on
/// the Mission; whether the cover was blown.
fn audit_cover(
    state: &DaemonState,
    mission_id: &str,
    audit: &CoverAudit,
    safe_house: Option<&SafeHouse>,
    model: Option<&str>,
) -> Result<bool, String> {
    let cover = state
        .roster
        .cover(&audit.policy)
        .map_err(|error| error.to_string())?;
    let safe_house =
        safe_house.ok_or_else(|| "no safe house to read the Mission's changes from".to_owned())?;
    // Without history there is nothing to inspect: report that, never a pass.
    let checkable = safe_house.supports_history();
    let commits = if checkable {
        safe_house.changes().map_err(|error| error.to_string())?
    } else {
        Vec::new()
    };
    let violations =
        cover.check_commits(&commits, audit.identity.as_ref(), model.unwrap_or_default());
    let report = CoverReport {
        policy: audit.policy.clone(),
        commits: commits.len(),
        checkable,
        blown: !violations.is_empty(),
        violations,
    };
    let blown = report.blown;
    state
        .missions
        .lock()
        .map_err(|_| "Mission book lock was poisoned".to_owned())?
        .set_cover_report(mission_id, report)
        .map_err(|error| format!("cover report could not be persisted: {error:?}"))?;
    Ok(blown)
}

fn publish_finished_event(
    state: &DaemonState,
    mission_id: &str,
    event: AgentEvent,
    finished: Option<FinishOutcome>,
) {
    // Nothing was finished: the Run is no longer the Mission's, and whoever took it over says
    // how the Mission goes on. A resume's new harness may be running by now.
    let Some(finished) = finished else {
        return;
    };
    let cover_blown = finished.cover_blown;
    let event = apply_finish_outcome(event, &finished);
    let event = if state.missions.lock().ok().is_some_and(|missions| {
        missions
            .get(mission_id)
            .is_some_and(|mission| mission.trial.is_some())
    }) {
        event
    } else {
        verdicts::hold_unapproved(state, mission_id, event)
    };
    // What the Mission's state follows; the queued event stays what the harness said.
    let settled = verification::verify_done(state, mission_id, event.clone());
    #[cfg(feature = "publisher")]
    if let Some(telemetry) = finished.telemetry {
        let (name, reason) = match settled.kind.as_str() {
            "completed" => (Some("done"), None),
            "failed" | "blown" => (
                Some("failed"),
                denied_reason(state, mission_id).or_else(|| order_reason(state, mission_id)),
            ),
            verdicts::HELD_EVENT => (Some("held"), Some(verdicts::NO_APPROVAL_CODE)),
            verification::VERIFYING_EVENT => (Some("verifying"), None),
            _ => (None, None),
        };
        if let Some(name) = name {
            telemetry.publish_lifecycle_for(name, reason);
        }
    }
    // What the Mission owes is recorded, and its probes started, before it stands `verifying`, so
    // whoever sees it there sees a run that is already being read back.
    if settled.kind == verification::VERIFYING_EVENT {
        verification::begin(state, mission_id);
    }
    apply_event_state(state, mission_id, &settled);
    queue_event(state, mission_id, event);
    if cover_blown {
        medical::report_incident(state, mission_id, IncidentKind::Blown);
    }
}

/// A failed Run's words, with what its login did under it when that may be why.
fn with_login_note(state: &DaemonState, mission_id: &str, mut event: AgentEvent) -> AgentEvent {
    if event.kind == "failed"
        && let Some(note) = logins::stale_note(state, mission_id)
    {
        event.text = Some(match event.text.take() {
            Some(text) => format!("{text}\n{note}"),
            None => note,
        });
    }
    event
}

fn apply_finish_outcome(mut event: AgentEvent, finished: &FinishOutcome) -> AgentEvent {
    if let Some(failure) = &finished.failure {
        event.kind = "failed".to_owned();
        event.text = Some(failure.clone());
    } else if finished.cover_blown && finished.fail_on_blow {
        event.kind = "blown".to_owned();
        event.text = Some("cover blown".to_owned());
    }
    event
}

fn stop_operation(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    let operation = state.runs.lock().ok().and_then(|mut runs| {
        if runs
            .get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, run))
        {
            runs.remove(mission_id)
                .inspect(|operation| operation.gate.close())
        } else {
            None
        }
    });
    let Some(operation) = operation else {
        return;
    };
    credentials::release(state, mission_id);
    // A runner keeps the harness going without this Station; the Mission stays Working, so the
    // next start re-attaches to it.
    if let Some(runner) = &operation.runner {
        runner.detached.store(true, Ordering::Release);
        tracing::info!(
            "Mission {mission_id:?} keeps running on its runner (Run {:?})",
            runner.key
        );
        return;
    }
    if let Ok(run) = operation.run.lock() {
        let _ = run.interrupt();
        let _ = run.close();
    }
    let blocked = if let Ok(mut missions) = state.missions.lock()
        && missions
            .get(mission_id)
            .is_some_and(|mission| mission.state == MissionState::Working)
    {
        missions
            .transition(mission_id, MissionState::Blocked)
            .is_ok()
    } else {
        false
    };
    #[cfg(feature = "publisher")]
    if blocked && let Some(telemetry) = &operation.telemetry {
        telemetry.publish_lifecycle("blocked");
    }
    #[cfg(not(feature = "publisher"))]
    let _ = blocked;
}

/// Removes what the Mission's overlays kept for it where it ran, when it was issued any.
async fn forget_overlays(state: &DaemonState, mission_id: &str) {
    let Some(manifest) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.operation(mission_id))
        .filter(|manifest| !manifest.overlays.is_empty())
    else {
        return;
    };
    let theater = manifest
        .theater_id
        .unwrap_or_else(|| LOCAL_THEATER.to_owned());
    let here = manifest.mode == ExecutionMode::Field
        && state
            .transports
            .theater(&theater)
            .is_none_or(|known| known.access == TheaterAccess::Local);
    let (worker, mission) = (state.clone(), mission_id.to_owned());
    let _ = tokio::task::spawn_blocking(move || {
        overlay_desk::forget(&worker, &mission, &theater, here);
    })
    .await;
}

async fn finalize_mission_resources(
    state: &DaemonState,
    mission_id: &str,
    interrupt: bool,
    was_final: bool,
) -> Result<(), ApiErrorResponse> {
    let operation = state
        .runs
        .lock()
        .map_err(|_| internal_error())?
        .remove(mission_id)
        .inspect(|operation| operation.gate.close());
    credentials::release(state, mission_id);
    forget_overlays(state, mission_id).await;
    let Some(operation) = operation else {
        if !was_final {
            finish_left_safe_house(state, mission_id).await;
        }
        return Ok(());
    };
    let report = tokio::task::spawn_blocking(move || {
        let run = operation
            .run
            .lock()
            .map_err(|_| "Run lock was poisoned".to_owned())?;
        if interrupt {
            run.interrupt()
                .map_err(|error| format!("provider interrupt failed: {error}"))?;
        }
        run.close()
            .map_err(|error| format!("provider close failed: {error}"))?;
        drop(run);
        operation
            .safe_house
            .filter(SafeHouse::is_isolated)
            .map(|safe_house| safe_house.finish().map_err(|error| error.to_string()))
            .transpose()
    })
    .await
    .map_err(|error| runtime_error(format!("provider close worker failed: {error}")))?
    .map_err(runtime_error)?;
    let Some(report) = report else {
        return Ok(());
    };
    state
        .missions
        .lock()
        .map_err(|_| internal_error())?
        .set_safe_house(mission_id, report)
        .map_err(mission_error)?;
    Ok(())
}

/// Opens again the safe house of a Mission with no live Run, when it left one: the one its
/// report says it kept, or for work in place what its launch's cover audit remembers.
async fn reopen_left_safe_house(
    state: &DaemonState,
    mission: &Mission,
    manifest: Option<&LaunchManifest>,
) -> Result<Option<SafeHouse>, ApiErrorResponse> {
    let Some(operation_id) = &mission.operation_id else {
        return Ok(None);
    };
    let configured = state.roster.operation(operation_id);
    let reopen = match (&mission.safe_house, &configured) {
        (Some(report), _) if report.kept => Some((report.clone(), true)),
        // Work in place has no report; the cover audit remembers where it began.
        (_, Ok(configured)) if !configured.workspace.isolate => manifest.and_then(|manifest| {
            manifest.cover.as_ref().map(|audit| {
                (
                    SafeHouseReport {
                        path: manifest.working_directory.clone(),
                        branch: None,
                        base: Some(audit.base.clone()).filter(|base| !base.is_empty()),
                        kept: true,
                        changes: Vec::new(),
                    },
                    false,
                )
            })
        }),
        _ => None,
    };
    let Some((report, isolate)) = reopen else {
        return Ok(None);
    };
    let configured = configured.map_err(configuration_error)?.clone();
    let plugins = state.plugins.clone();
    let name = mission
        .handle
        .clone()
        .unwrap_or_else(|| mission.mission_id.to_string());
    let title = mission.prompt.clone();
    let state_dir = state.station.state_dir().map_err(runtime_error)?;
    tokio::task::spawn_blocking(move || {
        open_safe_house(
            &plugins,
            &configured,
            &name,
            &title,
            Some(&state_dir),
            isolate,
            Some(report),
            None,
        )
    })
    .await
    .map_err(|error| runtime_error(format!("safe-house recovery worker failed: {error}")))?
    .map_err(configuration_error)
}

/// Finishes the safe house a Mission with no live Run left waiting (one that stalled, or
/// whose turn ended while it waited), now that the Mission has ended. What goes wrong is logged:
/// the Mission has ended either way, and its house stays where its report says.
async fn finish_left_safe_house(state: &DaemonState, mission_id: &str) {
    let Some(mission) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned())
    else {
        return;
    };
    let (Some(report), Some(operation_id)) = (
        mission.safe_house.clone().filter(|report| report.kept),
        mission.operation_id.clone(),
    ) else {
        return;
    };
    let Ok(configured) = state.roster.operation(&operation_id).cloned() else {
        return;
    };
    let (plugins, state_dir) = (state.plugins.clone(), state.station.state_dir().ok());
    let finished = tokio::task::spawn_blocking(move || {
        open_safe_house(
            &plugins,
            &configured,
            mission
                .handle
                .as_deref()
                .unwrap_or(mission.mission_id.as_str()),
            &mission.prompt,
            state_dir.as_deref(),
            true,
            Some(report),
            None,
        )?
        .map(|house| house.finish().map_err(|error| error.to_string()))
        .transpose()
    })
    .await;
    match finished {
        Ok(Ok(Some(report))) => {
            if let Ok(mut missions) = state.missions.lock() {
                let _ = missions.set_safe_house(mission_id, report);
            }
        }
        Ok(Ok(None)) => {}
        Ok(Err(error)) => {
            tracing::warn!(%error, "Mission {mission_id:?}: its safe house was not finished");
        }
        Err(error) => {
            tracing::warn!(%error, "Mission {mission_id:?}: its safe house was not finished");
        }
    }
}

async fn start_failure(
    state: &DaemonState,
    mission_id: &str,
    error: impl std::fmt::Display,
    safe_house: Option<SafeHouse>,
) -> ApiErrorResponse {
    credentials::release(state, mission_id);
    let mut message = error.to_string();
    if let Some(safe_house) = safe_house.filter(SafeHouse::is_isolated) {
        match tokio::task::spawn_blocking(move || safe_house.finish()).await {
            Ok(Ok(report)) if report.kept => {
                if let Ok(mut missions) = state.missions.lock() {
                    let _ = missions.set_safe_house(mission_id, report);
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(cleanup)) => {
                message.push_str(&format!("; safe-house cleanup failed: {cleanup}"));
            }
            Err(join_error) => {
                message.push_str(&format!("; safe-house cleanup worker failed: {join_error}"));
            }
        }
    }
    provider_error(message)
}

async fn start_failure_with_run(
    state: &DaemonState,
    mission_id: &str,
    error: impl std::fmt::Display,
    run: guatiao::library::Object<dyn AgentSession>,
    safe_house: Option<SafeHouse>,
) -> ApiErrorResponse {
    let mut message = error.to_string();
    match tokio::task::spawn_blocking(move || run.close().map_err(|error| error.to_string())).await
    {
        Ok(Ok(())) => {}
        Ok(Err(error)) => message.push_str(&format!("; provider close failed: {error}")),
        Err(error) => message.push_str(&format!("; provider close worker failed: {error}")),
    }
    start_failure(state, mission_id, message, safe_house).await
}

#[derive(Debug, Serialize)]
struct StartedMission {
    mission: Mission,
    handler_provider: String,
    terminal_provider: String,
    provider_id: Option<RunId>,
}

#[derive(Debug)]
struct ApiErrorResponse(StatusCode, Json<ApiError>);

impl axum::response::IntoResponse for ApiErrorResponse {
    fn into_response(self) -> axum::response::Response {
        (self.0, self.1).into_response()
    }
}

fn mission_error(error: MissionError) -> ApiErrorResponse {
    let status = match error {
        MissionError::NotFound => StatusCode::NOT_FOUND,
        MissionError::AlreadyExists
        | MissionError::InvalidTransition { .. }
        | MissionError::TerminalMission
        | MissionError::RunAlreadyAttached => StatusCode::CONFLICT,
        MissionError::EmptyPrompt | MissionError::InvalidOperation => StatusCode::BAD_REQUEST,
        MissionError::Persistence => StatusCode::INTERNAL_SERVER_ERROR,
    };
    ApiErrorResponse(
        status,
        Json(ApiError {
            error: format!("{error:?}"),
        }),
    )
}

fn internal_error() -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError {
            error: "internal state lock failed".to_owned(),
        }),
    )
}

fn provider_error(error: impl std::fmt::Display) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::BAD_GATEWAY,
        Json(ApiError {
            error: error.to_string(),
        }),
    )
}

fn runtime_error(error: impl std::fmt::Display) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError {
            error: error.to_string(),
        }),
    )
}

/// A start refusal no later try changes: the Mission fails with the reason, once.
fn unstartable(reason: impl std::fmt::Display) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(ApiError {
            error: reason.to_string(),
        }),
    )
}

fn configuration_error(error: impl std::fmt::Display) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::BAD_REQUEST,
        Json(ApiError {
            error: error.to_string(),
        }),
    )
}

fn conflict(message: &str) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::CONFLICT,
        Json(ApiError {
            error: message.to_owned(),
        }),
    )
}

fn bad_request(message: &str) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::BAD_REQUEST,
        Json(ApiError {
            error: message.to_owned(),
        }),
    )
}

fn forbidden(message: &str) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::FORBIDDEN,
        Json(ApiError {
            error: message.to_owned(),
        }),
    )
}

fn unavailable(message: &str) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::SERVICE_UNAVAILABLE,
        Json(ApiError {
            error: message.to_owned(),
        }),
    )
}

fn capacity_error(message: impl Into<String>) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::TOO_MANY_REQUESTS,
        Json(ApiError {
            error: message.into(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::path::Path;
    use std::sync::Mutex;

    use super::*;
    use crate::directorates::registry::store::FileRegistry;

    #[test]
    fn a_failed_cover_policy_marks_the_mission_blown() {
        let event = AgentEvent {
            kind: "completed".to_owned(),
            text: None,
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        };
        let finished = FinishOutcome {
            cover_blown: true,
            fail_on_blow: true,
            failure: None,
            #[cfg(feature = "publisher")]
            telemetry: None,
        };

        let event = apply_finish_outcome(event, &finished);

        assert_eq!(event.kind, "blown");
        assert_eq!(event.text.as_deref(), Some("cover blown"));
    }

    #[test]
    fn a_flagged_cover_preserves_the_agent_outcome() {
        let event = AgentEvent {
            kind: "completed".to_owned(),
            text: None,
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        };
        let finished = FinishOutcome {
            cover_blown: true,
            fail_on_blow: false,
            failure: None,
            #[cfg(feature = "publisher")]
            telemetry: None,
        };

        let event = apply_finish_outcome(event, &finished);

        assert_eq!(event.kind, "completed");
    }
    use crate::directorates::m::config::MemoryProvider;
    use crate::directorates::q::safehouse::{
        ChangeLog, SafeHouseInfo, SafeHouseProvider, SafeHouseRun,
    };
    use crate::directorates::q::terminal::{ExitInfo, Terminal, TerminalRun};
    use crate::directorates::registry::cables::{
        CableAction, CableGrant, CablePolicy, CableScope, CableTarget,
    };
    use crate::directorates::section_00::agent::{AgentHandler, AgentResume, AgentStart};
    use crate::guatiao::library::{Object, ProviderError, Registry};
    use crate::guatiao::{FromValue, Provider, Status, ToValue, Value};
    use coqui_acp_api::{LimitHit, LimitKind, Spend, UsageReport};
    use std::sync::atomic::AtomicI64;

    #[test]
    fn only_a_limit_that_follows_the_work_fills_the_window() {
        let limited = |hit: Option<LimitHit>| AgentEvent {
            kind: LIMIT_EVENT.to_owned(),
            text: Some("the limit".to_owned()),
            data: None,
            limit: hit,
            tools: Vec::new(),
            report: None,
        };
        let window = LimitHit::new(0)
            .kind(LimitKind::ContextWindow)
            .continuable(false);
        assert!(fills_the_window(&limited(Some(window.clone()))));
        let ended = failed_for_the_window(limited(Some(window.clone())));
        assert_eq!(ended.kind, "failed");
        assert!(
            ended
                .text
                .as_deref()
                .unwrap()
                .contains("even carried into a fresh session")
        );
        assert!(ended.limit.is_some(), "the report stays with the event");

        // A quota, or a limit that says nothing of its kind, is the account's.
        let quota = LimitHit::new(0)
            .kind(LimitKind::UsageQuota)
            .continuable(true);
        for hit in [Some(quota), Some(LimitHit::new(0)), None] {
            assert!(!fills_the_window(&limited(hit)));
        }
        // Only a limit is judged.
        let done = AgentEvent {
            kind: "completed".to_owned(),
            ..limited(Some(window))
        };
        assert!(!fills_the_window(&done));
    }

    fn no_transports() -> Arc<Transports> {
        Arc::new(Transports::build(
            &Theaters::default(),
            &plugins::Plugins::scan(&[]),
        ))
    }

    fn no_op_cables() -> Arc<CableRelay> {
        Arc::new(CableRelay::new(
            Arc::new(FileRegistry::scratch()),
            CablePolicy::default(),
            Vec::new,
            BTreeMap::new(),
        ))
    }

    async fn wait_for_event(state: &DaemonState, mission_id: &str) -> AgentEvent {
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                if let Some(event) = pop_event(state, mission_id) {
                    return event;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("daemon should queue the Run event")
    }

    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-agent", name = "Mock Agent", crate = crate::guatiao)]
    struct MockHandler;

    impl AgentHandler for MockHandler {
        fn start(
            &self,
            _request: AgentStart,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            std::thread::sleep(std::time::Duration::from_millis(100));
            Ok(MockRun::new(
                RunId::try_new("provider-id-007")
                    .map_err(|error| test_provider_error(&error.to_string()))?,
                "blocked",
            )
            .into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Ok(MockRun::new(request.run_id, "completed").into_object())
        }
    }

    pub(super) struct MockRun {
        run_id: RunId,
        events: Mutex<VecDeque<AgentEvent>>,
    }

    impl MockRun {
        pub(super) fn new(run_id: RunId, event: &str) -> Self {
            Self::with_event(
                run_id,
                AgentEvent {
                    kind: event.to_owned(),
                    text: None,
                    data: None,
                    limit: None,
                    tools: Vec::new(),
                    report: None,
                },
            )
        }

        pub(super) fn with_event(run_id: RunId, event: AgentEvent) -> Self {
            Self {
                run_id,
                events: Mutex::new(VecDeque::from([event])),
            }
        }
    }

    /// What a [`MockDeniedHandler`] is built with: an Agent's `handler_settings`, as a handler
    /// that takes them is.
    #[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema, Debug, Clone, Default)]
    #[map(crate = crate::guatiao, deny_unknown_fields)]
    pub(super) struct MockDeniedConfig {
        #[schema(section = "agent")]
        #[map(default)]
        allowed_tools: Vec<String>,
        #[schema(section = "agent")]
        command: Option<String>,
    }

    /// A provider whose harness refuses calls of `Write` and `Bash` in a turn that then completes,
    /// and which reports each line of its settings as a notice.
    #[derive(Provider)]
    #[provider(
        AgentHandler,
        id = "mock-denied",
        name = "Mock Denied",
        crate = crate::guatiao,
        config = MockDeniedConfig
    )]
    pub(super) struct MockDeniedHandler {
        notice: String,
    }

    impl TryFrom<MockDeniedConfig> for MockDeniedHandler {
        type Error = ProviderError;

        fn try_from(config: MockDeniedConfig) -> Result<Self, ProviderError> {
            let mut lines = Vec::new();
            if !config.allowed_tools.is_empty() {
                lines.push(format!("allowed_tools = {:?}", config.allowed_tools));
            }
            if let Some(command) = &config.command {
                lines.push(format!("command = {command:?}"));
            }
            Ok(Self {
                notice: lines.join(
                    "
",
                ),
            })
        }
    }

    impl AgentHandler for MockDeniedHandler {
        fn start(
            &self,
            _request: AgentStart,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let event = |kind: &str, text: &str| AgentEvent {
                kind: kind.to_owned(),
                text: Some(text.to_owned()),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            };
            Ok(MockRun {
                run_id: RunId::try_new("provider-id-denied")
                    .map_err(|error| test_provider_error(&error.to_string()))?,
                events: Mutex::new(VecDeque::from([
                    AgentEvent {
                        data: Some(
                            br#"[{"tool":"Write","target":"/work/a.txt"},{"tool":"Bash"}]"#
                                .to_vec(),
                        ),
                        ..event(DENIED_EVENT, "Write, Bash")
                    },
                    event("completed", "finished"),
                ])),
            }
            .into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let mut run = MockRun::new(request.run_id, "completed");
            if let Ok(events) = run.events.get_mut()
                && !self.notice.is_empty()
            {
                events.push_front(AgentEvent {
                    kind: "notice".to_owned(),
                    text: Some(self.notice.clone()),
                    data: None,
                    limit: None,
                    tools: Vec::new(),
                    report: None,
                });
            }
            Ok(run.into_object())
        }

        fn weakenings(
            &self,
        ) -> Result<Vec<crate::station::settings_status::SettingsNotice>, ProviderError> {
            Ok(self
                .notice
                .lines()
                .map(|line| {
                    crate::station::settings_status::SettingsNotice::fallback(
                        crate::station::settings_status::NoticeKind::Unavailable,
                        line,
                    )
                })
                .collect())
        }
    }

    /// A gateway that accepts every publication and sends each `(path, body)` down the channel;
    /// it runs until the test process ends.
    #[cfg(feature = "publisher")]
    pub(super) fn recording_gateway() -> (
        String,
        std::sync::mpsc::Receiver<(String, serde_json::Value)>,
    ) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let Ok(clone) = stream.try_clone() else {
                    continue;
                };
                let mut reader = BufReader::new(clone);
                let mut request_line = String::new();
                let mut length = 0;
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; length];
                if reader.read_exact(&mut body).is_err() {
                    continue;
                }
                let path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                let response = if path.starts_with("/v1/station/inputs/next") {
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else if path == "/v1/station/runs" {
                    "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 19\r\nConnection: close\r\n\r\n{\"next_sequence\":1}"
                } else {
                    "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                };
                let _ = stream.write_all(response.as_bytes());
                if !path.starts_with("/v1/station/inputs/next") {
                    let body = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
                    let _ = sender.send((path, body));
                }
            }
        });
        (origin, receiver)
    }

    /// Reads publications until `wanted` matches one, and answers it; a publication comes from
    /// another thread, so this waits as long as a loaded machine may need.
    #[cfg(feature = "publisher")]
    pub(super) fn wait_for_publication(
        requests: &std::sync::mpsc::Receiver<(String, serde_json::Value)>,
        mut wanted: impl FnMut(&str, &serde_json::Value) -> bool,
    ) -> Option<serde_json::Value> {
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            let (path, body) = requests.recv_timeout(left).ok()?;
            if wanted(&path, &body) {
                return Some(body);
            }
        }
        None
    }

    #[tokio::test]
    async fn a_finished_runs_events_are_filed_as_its_context_when_its_harness_keeps_none() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-denied\"\n");
        start_mission_by_id(&state, "mission-1").await;
        wait_for_done(&state, "mission-1").await;
        let mission = mission_state(&state, "mission-1");
        let run = mission.run_ids[0].as_str().to_owned();
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        let context = loop {
            if let Some(context) = state.intake.run_context(&run).unwrap() {
                break context;
            }
            assert!(std::time::Instant::now() < deadline, "no context was filed");
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        assert_eq!(
            context.owner,
            ContextOwner::Mission {
                operation: mission.operation_id.clone().unwrap(),
                mission: "mission-1".to_owned(),
            }
        );
        assert_eq!(context.handler, "mock-denied");
        assert_eq!(
            context.source,
            crate::directorates::registry::contexts::ContextSource::Events
        );
        assert!(
            context.content.contains("\"kind\":\"completed\""),
            "{}",
            context.content
        );
    }

    /// The reset time the limited mock reports, unless its Agent sets `MOCK_LIMIT_RESET=none`.
    const MOCK_RESET: i64 = 1_790_000_000;

    /// A provider whose first turn ends at a usage limit and whose resumed turn completes.
    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-limit", name = "Mock Limit", crate = crate::guatiao)]
    struct MockLimitedHandler;

    impl AgentHandler for MockLimitedHandler {
        fn start(
            &self,
            request: AgentStart,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let resets_at = match request.environment.get("MOCK_LIMIT_RESET") {
                Some(value) if value == "none" => None,
                _ => Some(MOCK_RESET),
            };
            Ok(MockRun::with_event(
                RunId::try_new("provider-id-limited")
                    .map_err(|error| test_provider_error(&error.to_string()))?,
                AgentEvent {
                    kind: LIMIT_EVENT.to_owned(),
                    text: Some("usage limit reached".to_owned()),
                    data: None,
                    limit: Some({
                        let mut hit = LimitHit::new(0);
                        hit.bucket = Some("five_hour".to_owned());
                        hit.resets_at = resets_at;
                        hit.retry_after = request
                            .environment
                            .get("MOCK_LIMIT_RETRY_AFTER")
                            .and_then(|secs| secs.parse().ok())
                            .map(Duration::from_secs);
                        hit
                    }),
                    tools: Vec::new(),
                    report: None,
                },
            )
            .into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            assert!(
                request.message.is_some(),
                "a Run resumed after a limit is told to carry on"
            );
            Ok(MockRun::new(request.run_id, "completed").into_object())
        }
    }

    /// A provider whose Run ends at a full context window: every Run when its Agent sets
    /// `MOCK_WINDOW=always`, else only the first of its Mission (`MOCK_WINDOW_KEY` names the test),
    /// and the next Run completes.
    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-window", name = "Mock Window", crate = crate::guatiao)]
    struct MockWindowHandler;

    impl AgentHandler for MockWindowHandler {
        fn start(
            &self,
            request: AgentStart,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            static SEEN: std::sync::OnceLock<Mutex<std::collections::BTreeSet<String>>> =
                std::sync::OnceLock::new();
            let key = format!(
                "{}/{}",
                request
                    .environment
                    .get("MOCK_WINDOW_KEY")
                    .map(String::as_str)
                    .unwrap_or_default(),
                request.mission_id
            );
            let first = SEEN.get_or_init(Mutex::default).lock().unwrap().insert(key);
            let always =
                request.environment.get("MOCK_WINDOW").map(String::as_str) == Some("always");
            let run_id = RunId::try_new(if first {
                "provider-id-window-1"
            } else {
                "provider-id-window-2"
            })
            .map_err(|error| test_provider_error(&error.to_string()))?;
            if !(first || always) {
                return Ok(MockRun::new(run_id, "completed").into_object());
            }
            Ok(MockRun::with_event(
                run_id,
                AgentEvent {
                    kind: LIMIT_EVENT.to_owned(),
                    text: Some("prompt is too long".to_owned()),
                    data: None,
                    limit: Some(
                        LimitHit::new(0)
                            .kind(LimitKind::ContextWindow)
                            .continuable(false),
                    ),
                    tools: Vec::new(),
                    report: None,
                },
            )
            .into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Ok(MockRun::new(request.run_id, "completed").into_object())
        }
    }

    /// A provider whose Run fills its context window once and declares compaction: asked to
    /// compact it reports a boundary, and any other message completes the turn.
    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-window-compact", name = "Mock Window Compact", crate = crate::guatiao)]
    struct MockWindowCompactHandler;

    impl AgentHandler for MockWindowCompactHandler {
        fn start(
            &self,
            _request: AgentStart,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let run_id = RunId::try_new("provider-id-window-compact")
                .map_err(|error| test_provider_error(&error.to_string()))?;
            let mut full = AgentEvent::new(LIMIT_EVENT, Some("prompt is too long".to_owned()));
            full.limit = Some(
                LimitHit::new(0)
                    .kind(LimitKind::ContextWindow)
                    .continuable(false),
            );
            Ok(WindowCompactRun {
                run: MockRun::with_event(run_id, full),
            }
            .into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Ok(MockRun::new(request.run_id, "completed").into_object())
        }

        fn session_commands(&self) -> Result<crate::SessionCommands, ProviderError> {
            Ok(crate::SessionCommands {
                compact: true,
                clear: false,
                unsupported_because: None,
            })
        }
    }

    /// A [`MockRun`] that answers a compact command with a boundary.
    struct WindowCompactRun {
        run: MockRun,
    }

    impl AgentSession for WindowCompactRun {
        fn session_id(&self) -> Result<Option<String>, ProviderError> {
            self.run.session_id()
        }

        fn send_message(&self, message: AgentMessage) -> Result<(), ProviderError> {
            let mut events = self.run.events.lock().unwrap();
            if let Some(crate::SessionCommand::Compact { .. }) =
                crate::SessionCommand::parse(&message.text).unwrap()
            {
                events.push_back(
                    crate::SessionChange {
                        tokens_before: Some(190_000),
                        tokens_after: Some(21_000),
                        ..crate::SessionChange::default()
                    }
                    .event(crate::COMPACTED_EVENT, None),
                );
            } else {
                RECORDED_MESSAGES
                    .lock()
                    .unwrap()
                    .push((self.run.run_id.to_string(), message.text));
            }
            events.push_back(AgentEvent::new("completed", None));
            Ok(())
        }

        fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
            self.run.next_event(timeout_ms)
        }

        fn interrupt(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        fn close(&self) -> Result<(), ProviderError> {
            Ok(())
        }
    }

    /// A provider whose Run reports the cumulative usage listed in its Agent's
    /// `MOCK_USAGE` (`input:output:cost_micro_usd`, comma separated) and then stays quiet.
    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-spend", name = "Mock Spend", crate = crate::guatiao)]
    struct MockSpendHandler;

    impl AgentHandler for MockSpendHandler {
        fn start(
            &self,
            request: AgentStart,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let reports = request
                .environment
                .get("MOCK_USAGE")
                .map(String::as_str)
                .unwrap_or_default();
            let events = reports
                .split(',')
                .filter(|report| !report.is_empty())
                .map(|report| {
                    let figures: Vec<u64> = report
                        .split(':')
                        .map(|figure| figure.parse().unwrap())
                        .collect();
                    AgentEvent {
                        kind: "text".to_owned(),
                        text: None,
                        data: None,
                        limit: None,
                        tools: Vec::new(),
                        report: Some({
                            let mut spend = Spend::new("spend");
                            spend.input = figures[0];
                            spend.output = figures[1];
                            spend.cost_micro_usd = Some(figures[2]);
                            let mut report = UsageReport::new();
                            report.spend = Some(spend);
                            report
                        }),
                    }
                })
                .collect::<VecDeque<_>>();
            let mut events = events;
            if let Some(tools) = request.environment.get("MOCK_TOOLS") {
                events.push_front(AgentEvent {
                    kind: "tool".to_owned(),
                    text: None,
                    data: None,
                    limit: None,
                    tools: tools.split(',').map(str::to_owned).collect(),
                    report: None,
                });
            }
            let run_id = RunId::try_new("provider-id-spend")
                .map_err(|error| test_provider_error(&error.to_string()))?;
            Ok(MockRun {
                run_id,
                events: Mutex::new(events),
            }
            .into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Ok(MockRun::new(request.run_id, "completed").into_object())
        }
    }

    impl AgentSession for MockRun {
        fn session_id(&self) -> Result<Option<String>, ProviderError> {
            Ok(Some(self.run_id.to_string()))
        }

        fn send_message(&self, message: AgentMessage) -> Result<(), ProviderError> {
            RECORDED_MESSAGES
                .lock()
                .unwrap()
                .push((self.run_id.to_string(), message.text));
            Ok(())
        }

        fn next_event(&self, _timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
            let event = self
                .events
                .lock()
                .map_err(|_| test_provider_error("mock run lock was poisoned"))?
                .pop_front();
            if event.is_none() {
                // An idle provider waits for its timeout instead of spinning the event pump.
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(event)
        }

        fn interrupt(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        fn close(&self) -> Result<(), ProviderError> {
            Ok(())
        }
    }

    #[derive(Default, Provider)]
    #[provider(Terminal, id = "mock-terminal", name = "Mock Terminal", crate = crate::guatiao)]
    struct MockTerminalProvider;

    impl Terminal for MockTerminalProvider {
        fn spawn(&self, _spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
            Ok(MockTerminalRun.into_object())
        }
    }

    struct MockTerminalRun;

    impl TerminalRun for MockTerminalRun {
        fn pid(&self) -> i64 {
            0
        }

        fn read(&self, _dst: &mut [u8], _timeout_ms: i64) -> Result<i64, ProviderError> {
            Ok(0)
        }

        fn write(&self, _data: &[u8]) -> Result<(), ProviderError> {
            Ok(())
        }

        fn resize(&self, _rows: i64, _cols: i64) -> Result<(), ProviderError> {
            Ok(())
        }

        fn kill(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        fn exit_status(&self, _timeout_ms: i64) -> Result<Value, ProviderError> {
            ExitInfo::default()
                .to_value()
                .map_err(|error| test_provider_error(&error.to_string()))
        }
    }

    #[derive(Default, Provider)]
    #[provider(SafeHouseProvider, id = "mock-safehouse", name = "Mock Safe House", crate = crate::guatiao)]
    struct MockSafeHouseProvider;

    /// Every Mission a mock safe house was opened for, with the checkpoint it started from.
    pub(super) static SAFE_HOUSE_OPENS: Mutex<Vec<(String, Option<SafeHouseCheckpoint>)>> =
        Mutex::new(Vec::new());

    /// Whether each Mission's mock safe house was told to allow work on a rewritten base.
    static SAFE_HOUSE_RELAXED: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());

    impl SafeHouseProvider for MockSafeHouseProvider {
        fn open(&self, spec: &Value) -> Result<Object<dyn SafeHouseRun>, ProviderError> {
            let spec = SafeHouseSpec::from_value(spec)
                .map_err(|error| test_provider_error(&error.to_string()))?;
            SAFE_HOUSE_RELAXED
                .lock()
                .unwrap()
                .push((spec.mission_id.clone(), spec.allow_rewritten_base));
            SAFE_HOUSE_OPENS
                .lock()
                .unwrap()
                .push((spec.mission_id.clone(), spec.checkpoint.clone()));
            if spec
                .reopen
                .as_ref()
                .is_some_and(|report| report.path.ends_with("vanished"))
            {
                return Err(test_provider_error("No such file or directory"));
            }
            // A kept safe house is re-attached where its report says it is.
            let path = match &spec.reopen {
                Some(report) => PathBuf::from(&report.path),
                None => Path::new(&spec.state_root)
                    .join("safe-houses")
                    .join(&spec.mission_id),
            };
            fs::create_dir_all(&path).map_err(|error| test_provider_error(&error.to_string()))?;
            Ok(MockSafeHouse {
                info: SafeHouseInfo {
                    path: path.to_string_lossy().into_owned(),
                    branch: Some(
                        spec.branch
                            .replace("{operation}", &spec.operation_id)
                            .replace("{id}", &spec.mission_id)
                            .replace("{slug}", &spec.title),
                    ),
                    base: Some("base0".to_owned()),
                    supports_history: true,
                    isolated: true,
                    detached: false,
                },
            }
            .into_object())
        }
    }

    use crate::Source;

    /// A Source provider that reports, as a tracker's provider does, the variables its
    /// credentials are read from, beside the one its settings name.
    #[derive(Debug, Provider)]
    #[provider(Source, id = "github", name = "Mock GitHub", config = MockForgeSettings, crate = crate::guatiao)]
    struct MockForge {
        token_env: String,
        labels: Vec<String>,
        web: Option<String>,
    }

    #[derive(crate::guatiao::ToValue, crate::guatiao::FromValue, crate::guatiao::Schema)]
    #[map(crate = crate::guatiao, deny_unknown_fields)]
    struct MockForgeSettings {
        #[schema(format = "credential-variable:GH_TOKEN,JIRA_TOKEN,GITHUB_TOKEN")]
        #[map(default = "MOCK_FORGE_TOKEN".to_owned())]
        token_env: String,
        #[map(default)]
        repo: String,
        #[map(default)]
        site: String,
        #[map(default)]
        project: String,
        #[map(default)]
        labels: Vec<String>,
    }

    impl TryFrom<MockForgeSettings> for MockForge {
        type Error = ProviderError;

        fn try_from(settings: MockForgeSettings) -> Result<Self, Self::Error> {
            Ok(Self {
                token_env: settings.token_env,
                labels: settings.labels,
                web: (!settings.site.is_empty()).then_some(settings.site),
            })
        }
    }

    impl crate::Source for MockForge {
        fn poll(&self, _: crate::SourcePoll) -> Result<crate::SourceBatch, ProviderError> {
            Ok(crate::SourceBatch {
                items: Vec::new(),
                cursor: None,
                retry_after_secs: None,
            })
        }

        fn facts(&self) -> Result<crate::SourceFacts, ProviderError> {
            Ok(crate::SourceFacts {
                credential_variables: vec![
                    self.token_env.clone(),
                    "GH_TOKEN".to_owned(),
                    "JIRA_TOKEN".to_owned(),
                ],
                intake_labels: self.labels.clone(),
                web: self.web.clone(),
                hosts: vec!["github.com".to_owned()],
                ..crate::SourceFacts::default()
            })
        }
    }

    /// A provider that keeps no history and works where the source is.
    #[derive(Default, Provider)]
    #[provider(SafeHouseProvider, id = "mock-plain", name = "Mock Plain", crate = crate::guatiao)]
    struct MockPlainProvider;

    impl SafeHouseProvider for MockPlainProvider {
        fn open(&self, spec: &Value) -> Result<Object<dyn SafeHouseRun>, ProviderError> {
            let spec = SafeHouseSpec::from_value(spec)
                .map_err(|error| test_provider_error(&error.to_string()))?;
            Ok(MockSafeHouse {
                info: SafeHouseInfo {
                    path: spec.source,
                    branch: None,
                    base: None,
                    supports_history: false,
                    isolated: false,
                    detached: false,
                },
            }
            .into_object())
        }
    }

    struct MockSafeHouse {
        info: SafeHouseInfo,
    }

    impl SafeHouseRun for MockSafeHouse {
        fn info(&self) -> Result<Value, ProviderError> {
            self.info
                .to_value()
                .map_err(|error| test_provider_error(&error.to_string()))
        }

        fn changes(&self) -> Result<Value, ProviderError> {
            ChangeLog::default()
                .to_value()
                .map_err(|error| test_provider_error(&error.to_string()))
        }

        fn finish(&self) -> Result<Value, ProviderError> {
            let _ = fs::remove_dir_all(&self.info.path);
            SafeHouseReport {
                path: self.info.path.clone(),
                branch: self.info.branch.clone(),
                base: self.info.base.clone(),
                kept: false,
                changes: Vec::new(),
            }
            .to_value()
            .map_err(|error| test_provider_error(&error.to_string()))
        }

        fn checkpoint(&self, spec: &Value) -> Result<Value, ProviderError> {
            let spec = crate::directorates::q::safehouse::CheckpointSpec::from_value(spec)
                .map_err(|error| test_provider_error(&error.to_string()))?;
            let branch = self.info.branch.clone().unwrap_or_default();
            SafeHouseCheckpoint {
                remote: spec.remote,
                commit: format!("checkpoint-of-{branch}"),
                branch,
                base: self.info.base.clone(),
            }
            .to_value()
            .map_err(|error| test_provider_error(&error.to_string()))
        }

        /// Unexported work is what `.mock-unexported` lists, one change a line; `.mock-dirty`
        /// stands for uncommitted changes.
        fn exports(&self) -> Result<Value, ProviderError> {
            let path = Path::new(&self.info.path);
            crate::directorates::q::safehouse::SafeHouseExports {
                unexported: fs::read_to_string(path.join(".mock-unexported"))
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_owned)
                    .collect(),
                dirty: path.join(".mock-dirty").exists(),
                ignored: fs::read_to_string(path.join(".mock-ignored"))
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_owned)
                    .collect(),
            }
            .to_value()
            .map_err(|error| test_provider_error(&error.to_string()))
        }

        fn discard(&self) -> Result<(), ProviderError> {
            if !self.info.isolated {
                return Err(test_provider_error("work in place is never removed"));
            }
            match fs::remove_dir_all(&self.info.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(test_provider_error(&error.to_string())),
            }
        }
    }

    crate::guatiao::local_providers!(
        id = "ai6-server-test-providers",
        version = "0.0.0",
        providers = [
            MockHandler,
            super::cable_reach_tests::MockCablesHandler,
            super::cable_wake_tests::MockWakeHandler,
            MockLimitedHandler,
            MockWindowHandler,
            MockWindowCompactHandler,
            super::accounts::testing::MockPooledHandler,
            MockSpendHandler,
            MockRecordingHandler,
            MockDripHandler,
            MockLinesHandler,
            MockDeniedHandler,
            MockTerminalProvider,
            MockSafeHouseProvider,
            MockPlainProvider,
            MockForge,
            super::stream_tests::MockStreamHandler,
            super::ephemeral::testing::MockMaker,
            super::vetting::testing::MockVerdictHandler,
            super::review::testing::MockAuthorHandler,
            super::review::testing::MockReviewerHandler,
            super::preflight::tests::MockDeciderHandler,
            super::placement_tests::MockProgramHandler,
            super::standing::testing::MockStandingHandler,
            super::charge_tests::MockChargeHandler,
            super::charge_tests::MockCompactingChargeHandler,
            super::charge_tests::MockClaudeShapedHandler,
            super::charge_tests::MockCodexShapedHandler,
            super::charge_tests::MockAskingHandler,
            super::charge_tests::MockDeskHandler
        ]
    );

    fn test_provider_error(message: &str) -> ProviderError {
        ProviderError::new(Status::GUATIAO_ERR_INTERNAL, message)
    }

    fn test_plugins() -> plugins::Plugins {
        let mut registry = Registry::new("ai6-test", env!("CARGO_PKG_VERSION"));
        registry
            .register_local("ai6-server-test-providers", library)
            .expect("mock providers should register");
        plugins::Plugins::from_registry(registry)
            .stand_in("mock-dir", super::ephemeral::testing::mock_dir())
    }

    #[test]
    fn a_key_the_providers_schema_does_not_know_is_refused_naming_the_provider_and_the_key() {
        let plugins = test_plugins();
        let named = |error: &str, provider: &str| {
            assert!(
                error.contains(&format!("{provider:?}")) && error.contains("\"bogus\""),
                "{error}"
            );
        };
        let handler = serde_json::json!({"allowed_tools": ["x"], "bogus": 1});
        let error = plugins
            .handler_from_settings(
                "mock-denied",
                &crate::provider_settings::ChosenSettings::from_serde(&handler).unwrap(),
            )
            .err()
            .unwrap();
        named(&error.to_string(), "mock-denied");
        let maker = crate::ChosenSettings::new()
            .with("root", "/tmp")
            .with("bogus", 1);
        let error = plugins
            .theater_provider_from_settings("mock-maker", &maker)
            .err()
            .unwrap();
        named(&error.to_string(), "mock-maker");
        let ok = crate::ChosenSettings::new().with("root", "/tmp");
        assert!(
            plugins
                .theater_provider_from_settings("mock-maker", &ok)
                .is_ok()
        );
    }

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

    async fn start_json_mission(state: &DaemonState) -> ApiErrorResponse {
        let started = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await;
        match started {
            Ok(_) => panic!("the Mission is refused before its harness starts"),
            Err(error) => error,
        }
    }

    /// A Mission whose handler speaks JSON is refused, with the reason, when the only terminal
    /// provider gives it a terminal, or when the Station pins one that does.
    #[tokio::test]
    async fn a_json_harness_is_refused_a_terminal_at_mission_start() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", "[agent.007]\nhandler = \"json-agent\"\n");
        state.station = StationConfig::default();
        state.plugins = Arc::new(plugins::testing::terminal_choice(false));
        let ApiErrorResponse(status, Json(error)) = start_json_mission(&state).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            error.error.contains("without a terminal (`pipe`)"),
            "{}",
            error.error
        );

        state.station = StationConfig::builder().terminal("pty").build();
        state.plugins = Arc::new(plugins::testing::terminal_choice(true));
        let ApiErrorResponse(status, Json(error)) = start_json_mission(&state).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error.error.contains("`pty` is pinned"), "{}", error.error);
        assert_eq!(
            mission_state(&state, "mission-1").state,
            MissionState::Queued,
            "a refused start leaves the Mission queued"
        );
    }

    fn capacity_test_state(root: &Path, station_limit: usize, agent_limit: usize) -> DaemonState {
        test_state(
            root,
            &format!("max_concurrent = {station_limit}\n"),
            &format!("[agent.007]\nhandler = \"mock-agent\"\nmax_concurrent = {agent_limit}\n"),
        )
    }

    /// A state with Missions `mission-1` and `mission-2` queued for Agent 007 of Operation G.
    pub(super) fn test_state(root: &Path, operation_settings: &str, agents: &str) -> DaemonState {
        let checkout = root.join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            root.join("operations.toml"),
            format!(
                "[operation.G]\npath = {:?}\n{operation_settings}",
                checkout.to_string_lossy()
            ),
        )
        .unwrap();
        fs::write(root.join("agents.toml"), agents).unwrap();
        let mut missions = MissionStore::default();
        for id in ["mission-1", "mission-2"] {
            missions
                .create(
                    MissionId::try_new(id).unwrap(),
                    Some("G".to_owned()),
                    format!("work for {id}"),
                    Some("007".to_owned()),
                    None,
                )
                .unwrap();
        }

        DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::read_dir(root).unwrap()),
            intake: Arc::new(FileRegistry::open(root.join("registry"))),
            missions: Arc::new(Mutex::new(missions)),
            runs: Arc::new(Mutex::new(BTreeMap::new())),
            cables: no_op_cables(),
            station_id: "test".to_owned(),
            station: StationConfig::builder().terminal("mock-terminal").build(),
            transports: no_transports(),
            #[cfg(feature = "publisher")]
            publisher: None,
            starting: Arc::new(Mutex::new(BTreeSet::new())),
            max_concurrent_missions: 4,
            watchdog: WatchdogConfig::default(),
            retry_after: Arc::new(Mutex::new(BTreeMap::new())),
            startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
            events: Arc::new(Mutex::new(BTreeMap::new())),
            event_ready: Arc::new(Notify::new()),
            stopping: Arc::new(AtomicBool::new(false)),
            event_pumps: Arc::new(Mutex::new(Vec::new())),
            clock: Clock::system(),
            vetting: Default::default(),
            models: Default::default(),
            usage_reads: Default::default(),
            failed_routes: Default::default(),
            capacity_seen: Default::default(),
            charges: Default::default(),
            hub: Default::default(),
            ledgers: Default::default(),
            fenced_noted: Default::default(),
            #[cfg(feature = "cables-mcp")]
            secret_runs: Default::default(),
        }
    }

    async fn start_first_mission(state: &DaemonState) {
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        wait_for_state(state, "mission-1", MissionState::Blocked).await;
    }

    pub(super) async fn wait_for_state(
        state: &DaemonState,
        mission_id: &str,
        wanted: MissionState,
    ) {
        let mut last = None;
        // Long enough for a machine busy with other builds; a passing test never waits this long.
        let reached = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                last = state
                    .missions
                    .lock()
                    .unwrap()
                    .get(mission_id)
                    .map(|mission| (mission.state, mission.blocked_reason.clone()));
                if last.as_ref().is_some_and(|(seen, _)| *seen == wanted) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(
            reached.is_ok(),
            "Mission {mission_id} never reached {wanted:?}; it was last (state, reason) {last:?}"
        );
    }

    /// Waits for a Mission to be verifying, in the book and in its Run record, which is
    /// written just after: a decision is taken on the record.
    pub(super) async fn wait_for_verifying(state: &DaemonState, mission_id: &str) {
        wait_for_state(state, mission_id, MissionState::Verifying).await;
        let recorded = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let result = state
                    .intake
                    .latest_run(mission_id)
                    .unwrap()
                    .and_then(|record| record.result);
                if result.is_some_and(|result| result.state == MissionState::Verifying) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(
            recorded.is_ok(),
            "Mission {mission_id}'s record never said verifying"
        );
    }

    /// Waits for a Mission of an Operation to settle done: its Run ends and it goes verifying,
    /// a person confirms it as the gateway would record, and the Station settles it.
    pub(super) async fn wait_for_done(state: &DaemonState, mission_id: &str) {
        wait_for_verifying(state, mission_id).await;
        let operation = state
            .missions
            .lock()
            .unwrap()
            .get(mission_id)
            .and_then(|mission| mission.operation_id.clone())
            .expect("a verifying Mission has an Operation");
        let confirmed = crate::directorates::registry::runs::MissionVerdict::new(
            crate::directorates::registry::runs::OutcomeVerdict::Confirmed,
            "person-test",
            state.clock.now() as f64,
            Some("checked".to_owned()),
        );
        state
            .intake
            .record_verdict(&operation, mission_id, &confirmed)
            .unwrap();
        verdicts::settle_held(state);
        wait_for_state(state, mission_id, MissionState::Done).await;
    }

    /// A state whose clock stands at `start` and moves only when the test stores a new time.
    pub(super) fn limited_state(
        root: &Path,
        operation_settings: &str,
        agents: &str,
        start: i64,
    ) -> (DaemonState, Arc<AtomicI64>) {
        let mut state = test_state(root, operation_settings, agents);
        let now = Arc::new(AtomicI64::new(start));
        let reading = now.clone();
        state.clock = Clock(Arc::new(move || reading.load(Ordering::SeqCst)));
        (state, now)
    }

    pub(super) async fn start_mission_one(state: &DaemonState) {
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
    }

    #[tokio::test]
    async fn a_run_that_fills_its_window_is_replaced_by_one_fresh_run_that_goes_on() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = limited_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-window\"\n[agent.007.env]\nMOCK_WINDOW_KEY = \"goes-on\"\n",
            1_000,
        );
        start_mission_one(&state).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            while state
                .missions
                .lock()
                .unwrap()
                .get("mission-1")
                .map(|mission| mission.state)
                != Some(MissionState::Queued)
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the Mission is queued for a fresh Run, not parked or failed");
        let first = run_hold(&state, "mission-1").unwrap();
        tokio::time::timeout(Duration::from_secs(60), async {
            while state.intake.run(&first.id).unwrap().unwrap().status != RunStatus::Ended {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the full Run is closed");
        let record = state.intake.run(&first.id).unwrap().unwrap();
        assert_eq!(
            record.result.unwrap().reason.as_deref(),
            Some(RunResult::WINDOW_FULL)
        );
        assert!(
            can_compact(&state, "mission-1"),
            "the next Run has not started over yet"
        );

        schedule_queued_once(&state).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            while run_hold(&state, "mission-1").is_none_or(|hold| hold.number != 2) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("a second Run starts");
        let second = run_hold(&state, "mission-1").unwrap();
        let record = state.intake.run(&second.id).unwrap().unwrap();
        assert_eq!(record.predecessor.as_deref(), Some(first.id.as_str()));
        assert!(
            !can_compact(&state, "mission-1"),
            "a second full window would not be given a third Run"
        );
    }

    /// A Headquarters Station with no execution role of its own over `registry`, posting
    /// Agent 007 with `handler` to Operation G.
    pub(super) fn control_only_state(root: &Path, handler: &str) -> DaemonState {
        fs::write(
            root.join("operations.toml"),
            "[operation.G]\nworkspace = { source = \"/srv/g\" }\n",
        )
        .unwrap();
        fs::write(
            root.join("agents.toml"),
            format!("[agent.007]\nhandler = {handler:?}\n"),
        )
        .unwrap();
        DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::read_dir(root).unwrap()),
            intake: Arc::new(FileRegistry::open(root.join("registry"))),
            missions: Arc::new(Mutex::new(MissionStore::default())),
            runs: Arc::new(Mutex::new(BTreeMap::new())),
            cables: no_op_cables(),
            station_id: "hq".to_owned(),
            station: StationConfig::builder()
                .roles([StationRole::Control])
                .build(),
            transports: no_transports(),
            #[cfg(feature = "publisher")]
            publisher: None,
            starting: Arc::new(Mutex::new(BTreeSet::new())),
            max_concurrent_missions: DEFAULT_MAX_CONCURRENT_MISSIONS,
            watchdog: WatchdogConfig::default(),
            retry_after: Arc::new(Mutex::new(BTreeMap::new())),
            startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
            events: Arc::new(Mutex::new(BTreeMap::new())),
            event_ready: Arc::new(Notify::new()),
            stopping: Arc::new(AtomicBool::new(false)),
            event_pumps: Arc::new(Mutex::new(Vec::new())),
            clock: Clock::system(),
            vetting: Default::default(),
            models: Default::default(),
            usage_reads: Default::default(),
            failed_routes: Default::default(),
            capacity_seen: Default::default(),
            charges: Default::default(),
            hub: Default::default(),
            ledgers: Default::default(),
            fenced_noted: Default::default(),
            #[cfg(feature = "cables-mcp")]
            secret_runs: Default::default(),
        }
    }

    /// Checks `station` in as an execution Station running `running` of `capacity` Missions
    /// with `handlers`.
    pub(super) fn worker_check_in(
        state: &DaemonState,
        station: &str,
        (running, capacity): (usize, usize),
        handlers: &[&str],
    ) {
        state
            .intake
            .check_in(
                station,
                serde_json::from_value(serde_json::json!({
                    "roles": ["execution"],
                    "capacity": capacity,
                    "running": running,
                    "handlers": handlers,
                    "theaters": [
                        crate::directorates::m::theaters::TheaterSummary::local()
                    ]
                }))
                .unwrap(),
            )
            .unwrap();
    }

    fn queue_brief(state: &DaemonState, id: &str, agent: Option<&str>) -> String {
        let mut brief = serde_json::json!({
            "title": format!("Work {id}"), "id": id, "source": "manual", "operation": "G"
        });
        if let Some(agent) = agent {
            brief["agent"] = serde_json::json!(agent);
        }
        let brief: Brief = serde_json::from_value(brief).unwrap();
        state.intake.submit_brief(&brief).unwrap();
        brief.key()
    }

    fn require<T>(result: Result<T, ApiErrorResponse>, message: &str) -> T {
        match result {
            Ok(value) => value,
            Err(ApiErrorResponse(_, Json(body))) => panic!("{message}: {}", body.error),
        }
    }

    /// A Working Mission with a quiet mock Run registered under `gate`.
    fn quiet_run_state(
        mission_id: &str,
        gate: RunGate,
    ) -> (
        DaemonState,
        Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    ) {
        mock_run_state(mission_id, gate, None, VecDeque::new())
    }

    fn mock_run_state(
        mission_id: &str,
        gate: RunGate,
        trial: Option<crate::directorates::registry::trials::Trial>,
        events: VecDeque<AgentEvent>,
    ) -> (
        DaemonState,
        Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    ) {
        let mission_id = MissionId::try_new(mission_id).unwrap();
        let run_id = RunId::try_new("provider-id-quiet").unwrap();
        let mut missions = MissionStore::default();
        missions
            .create_marked(
                mission_id.clone(),
                None,
                "keep working".to_owned(),
                Some("007".to_owned()),
                None,
                trial,
            )
            .unwrap();
        missions
            .transition(mission_id.as_str(), MissionState::Working)
            .unwrap();
        missions
            .attach_run(mission_id.as_str(), run_id.clone())
            .unwrap();
        let run = Arc::new(Mutex::new(
            MockRun {
                run_id: run_id.clone(),
                events: Mutex::new(events),
            }
            .into_object(),
        ));
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::default()),
            intake: Arc::new(FileRegistry::scratch()),
            missions: Arc::new(Mutex::new(missions)),
            runs: Arc::new(Mutex::new(BTreeMap::new())),
            cables: no_op_cables(),
            station_id: "test".to_owned(),
            station: StationConfig::builder().terminal("mock-terminal").build(),
            transports: no_transports(),
            #[cfg(feature = "publisher")]
            publisher: None,
            starting: Arc::new(Mutex::new(BTreeSet::new())),
            max_concurrent_missions: DEFAULT_MAX_CONCURRENT_MISSIONS,
            watchdog: WatchdogConfig::default(),
            retry_after: Arc::new(Mutex::new(BTreeMap::new())),
            startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
            events: Arc::new(Mutex::new(BTreeMap::new())),
            event_ready: Arc::new(Notify::new()),
            stopping: Arc::new(AtomicBool::new(false)),
            event_pumps: Arc::new(Mutex::new(Vec::new())),
            clock: Clock::system(),
            vetting: Default::default(),
            models: Default::default(),
            usage_reads: Default::default(),
            failed_routes: Default::default(),
            capacity_seen: Default::default(),
            charges: Default::default(),
            hub: Default::default(),
            ledgers: Default::default(),
            fenced_noted: Default::default(),
            #[cfg(feature = "cables-mcp")]
            secret_runs: Default::default(),
        };
        state.runs.lock().unwrap().insert(
            mission_id.to_string(),
            AgentOperation {
                handler_provider: "mock-agent".to_owned(),
                terminal_provider: "mock-terminal".to_owned(),
                working_directory: ".".to_owned(),
                environment: BTreeMap::new(),
                model: None,
                effort: None,
                cover: None,
                safe_house: None,
                run: run.clone(),
                watchdog: Watchdog::default(),
                exposure: ExposureGate::default(),
                gate,
                run_id: Some(run_id),
                clearance: "field".to_owned(),
                resumed: false,
                cache: None,
                runner: None,
                reach: ReachWatch::default(),
                _web_proxy: None,
                #[cfg(feature = "cables-mcp")]
                cables_mcp: None,
                #[cfg(feature = "cables-mcp")]
                _theater_mcp: None,
                #[cfg(feature = "publisher")]
                telemetry: None,
            },
        );

        (state, run)
    }

    /// The kinds of the events a Mission has queued so far.
    fn queued_kinds(state: &DaemonState, mission: &str) -> Vec<String> {
        state
            .events
            .lock()
            .unwrap()
            .get(mission)
            .map(|queue| queue.iter().map(|event| event.kind.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn finishing_a_mission_without_history_records_cover_as_not_checkable() {
        let run_id = RunId::try_new("run-plain").unwrap();
        let mission_id = MissionId::try_new("mission-plain").unwrap();
        let mut missions = MissionStore::default();
        missions
            .create(
                mission_id.clone(),
                None,
                "work in a copy".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        missions
            .transition(mission_id.as_str(), MissionState::Working)
            .unwrap();
        let run = Arc::new(Mutex::new(
            MockRun {
                run_id: run_id.clone(),
                events: Mutex::new(VecDeque::new()),
            }
            .into_object(),
        ));
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::default()),
            intake: Arc::new(FileRegistry::scratch()),
            missions: Arc::new(Mutex::new(missions)),
            runs: Arc::new(Mutex::new(BTreeMap::new())),
            cables: no_op_cables(),
            station_id: "test".to_owned(),
            station: StationConfig::builder().terminal("mock-terminal").build(),
            transports: no_transports(),
            #[cfg(feature = "publisher")]
            publisher: None,
            starting: Arc::new(Mutex::new(BTreeSet::new())),
            max_concurrent_missions: DEFAULT_MAX_CONCURRENT_MISSIONS,
            watchdog: WatchdogConfig::default(),
            retry_after: Arc::new(Mutex::new(BTreeMap::new())),
            startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
            events: Arc::new(Mutex::new(BTreeMap::new())),
            event_ready: Arc::new(Notify::new()),
            stopping: Arc::new(AtomicBool::new(false)),
            event_pumps: Arc::new(Mutex::new(Vec::new())),
            clock: Clock::system(),
            vetting: Default::default(),
            models: Default::default(),
            usage_reads: Default::default(),
            failed_routes: Default::default(),
            capacity_seen: Default::default(),
            charges: Default::default(),
            hub: Default::default(),
            ledgers: Default::default(),
            fenced_noted: Default::default(),
            #[cfg(feature = "cables-mcp")]
            secret_runs: Default::default(),
        };
        let spec = SafeHouseSpec {
            operation_id: "G".to_owned(),
            mission_id: mission_id.to_string(),
            title: "work in a copy".to_owned(),
            source: ".".to_owned(),
            base: "HEAD".to_owned(),
            branch: "{id}".to_owned(),
            isolate: false,
            state_root: ".".to_owned(),
            reopen: None,
            checkpoint: None,
            trial: None,
            clone: None,
            repository: None,
            allow_rewritten_base: false,
        };
        let house = SafeHouse::open(&MockPlainProvider, &spec).unwrap();
        state.runs.lock().unwrap().insert(
            mission_id.to_string(),
            AgentOperation {
                handler_provider: "mock-agent".to_owned(),
                terminal_provider: "mock-terminal".to_owned(),
                working_directory: ".".to_owned(),
                environment: BTreeMap::new(),
                model: None,
                effort: None,
                cover: Some(CoverAudit {
                    policy: "covert".to_owned(),
                    base: String::new(),
                    identity: None,
                    fail_on_blow: true,
                }),
                safe_house: Some(house),
                run: run.clone(),
                watchdog: Watchdog::default(),
                exposure: ExposureGate::default(),
                gate: RunGate::default(),
                run_id: Some(run_id),
                clearance: "field".to_owned(),
                resumed: false,
                cache: None,
                runner: None,
                reach: ReachWatch::default(),
                _web_proxy: None,
                #[cfg(feature = "cables-mcp")]
                cables_mcp: None,
                #[cfg(feature = "cables-mcp")]
                _theater_mcp: None,
                #[cfg(feature = "publisher")]
                telemetry: None,
            },
        );

        let outcome = finish_operation(&state, mission_id.as_str(), &run, None).unwrap();

        assert!(outcome.failure.is_none() && !outcome.cover_blown);
        let report = state
            .missions
            .lock()
            .unwrap()
            .get(mission_id.as_str())
            .unwrap()
            .cover
            .clone()
            .expect("a cover report is recorded");
        assert!(!report.checkable, "no history is not a pass");
        assert!(!report.blown && report.commits == 0 && report.violations.is_empty());
    }

    /// Waits until the Mission's ledger satisfies `ready`, and returns it.
    async fn wait_for_usage(
        state: &DaemonState,
        mission_id: &str,
        ready: impl Fn(&crate::MissionUsage) -> bool,
    ) -> crate::MissionUsage {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Ok(Some(usage)) = state.intake.mission_usage(Some("G"), mission_id)
                    && ready(&usage)
                {
                    return usage;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("Mission {mission_id} never reached the expected usage"))
    }

    pub(super) async fn start_mission_by_id(state: &DaemonState, mission_id: &str) {
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
    }

    fn exposure_sources(state: &DaemonState, mission_id: &str) -> Vec<String> {
        state
            .intake
            .mission_exposure(mission_id)
            .unwrap()
            .into_iter()
            .map(|exposure| exposure.source)
            .collect()
    }

    pub(super) fn mission_state(state: &DaemonState, mission_id: &str) -> Mission {
        state
            .missions
            .lock()
            .unwrap()
            .get(mission_id)
            .unwrap()
            .clone()
    }

    /// What the Station handed the recording handler, one entry per start or resume.
    pub(super) static RECORDED_STARTS: Mutex<Vec<AgentStart>> = Mutex::new(Vec::new());
    pub(super) static RECORDED_RESUMES: Mutex<Vec<AgentResume>> = Mutex::new(Vec::new());
    /// Every message a mock Run was sent, with its provider ID.
    pub(super) static RECORDED_MESSAGES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-recorder", name = "Mock Recorder", crate = crate::guatiao)]
    struct MockRecordingHandler;

    impl AgentHandler for MockRecordingHandler {
        fn start(
            &self,
            request: AgentStart,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            RECORDED_STARTS.lock().unwrap().push(request);
            Ok(MockRun::new(
                RunId::try_new("provider-id-remote")
                    .map_err(|error| test_provider_error(&error.to_string()))?,
                "blocked",
            )
            .into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let run_id = request.run_id.clone();
            RECORDED_RESUMES.lock().unwrap().push(request);
            Ok(MockRun::new(run_id, "blocked").into_object())
        }
    }

    /// A Station whose Operation `G` is bound to the Theater `phone`, which only a fake
    /// transport reaches, plus one queued Mission with a unique ID.
    fn remote_hands_state(
        root: &Path,
        theater_root: &Path,
        theater: Theater,
    ) -> (DaemonState, String) {
        let state = test_state(root, "", "[agent.007]\nhandler = \"mock-recorder\"\n");
        fs::write(
            root.join("operations.toml"),
            "[operation.G]\ntheater = \"phone\"\n",
        )
        .unwrap();
        let mission_id = format!("remote-hands-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "edit the file on the phone".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        let mut theaters = Theaters::default();
        theaters.insert(theater.clone()).unwrap();
        let transports = Transports::build(&theaters, &plugins::Plugins::scan(&[])).transport(
            theater,
            Box::new(
                crate::station::transports::testing::DirTransport::new(theater_root)
                    .memory_environment(),
            ),
        );
        let mut state = state;
        state.roster = Arc::new(Roster::read_dir(root).unwrap());
        state.transports = Arc::new(transports);
        (state, mission_id)
    }

    fn phone() -> Theater {
        Theater::new(
            "phone",
            TheaterAccess::Transport(crate::TransportAccess::new("dir")),
        )
        .workdir("/work")
    }

    #[cfg(feature = "cables-mcp")]
    async fn call_theater_tool(
        environment: &BTreeMap<String, String>,
        tool: &'static str,
        arguments: serde_json::Value,
    ) -> (bool, String) {
        use rmcp::ServiceExt;
        use rmcp::model::{CallToolRequestParams, ContentBlock};
        use rmcp::transport::{
            StreamableHttpClientTransport,
            streamable_http_client::StreamableHttpClientTransportConfig,
        };
        let transport = StreamableHttpClientTransport::with_client(
            crate::http::mcp_client(),
            StreamableHttpClientTransportConfig::with_uri(
                environment["AI6_THEATER_MCP_URL"].clone(),
            )
            .auth_header(environment["AI6_THEATER_MCP_TOKEN"].clone()),
        );
        let client = ().serve(transport).await.unwrap();
        let response = client
            .call_tool(
                CallToolRequestParams::new(tool)
                    .with_arguments(serde_json::from_value(arguments).unwrap()),
            )
            .await
            .unwrap();
        client.cancel().await.unwrap();
        let [ContentBlock::Text(text)] = response.content.as_slice() else {
            panic!("a tool answers one text block");
        };
        (response.is_error == Some(true), text.text.clone())
    }

    #[tokio::test]
    async fn a_handler_is_given_the_clearance_the_agent_works_at_when_it_starts_and_resumes() {
        use crate::directorates::registry::clearance::ClearanceGrant;
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n",
        );
        let mission = format!("clearance-at-launch-{}", std::process::id());
        let other = format!("clearance-at-start-{}", std::process::id());
        for id in [&mission, &other] {
            state
                .missions
                .lock()
                .unwrap()
                .create(
                    MissionId::try_new(id).unwrap(),
                    Some("G".to_owned()),
                    "work".to_owned(),
                    Some("007".to_owned()),
                    None,
                )
                .unwrap();
        }
        let start = |id: String| {
            let state = state.clone();
            async move {
                let _ = start_mission(
                    State(state),
                    axum::extract::Path(id),
                    Json(StartMission {
                        working_directory: None,
                        initial_context: Vec::new(),
                        environment: BTreeMap::new(),
                    }),
                )
                .await
                .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
            }
        };
        let resume = |id: String| {
            let state = state.clone();
            async move {
                let _ = resume_mission(
                    State(state),
                    axum::extract::Path(id),
                    Json(ResumeMission {
                        message: Some("carry on".to_owned()),
                        environment: BTreeMap::new(),
                    }),
                )
                .await
                .unwrap_or_else(|error| panic!("resume failed: {:?}", error.1.0.error));
            }
        };
        let started_at = |id: &str| {
            RECORDED_STARTS
                .lock()
                .unwrap()
                .iter()
                .find(|request| request.mission_id.as_str() == id)
                .expect("the handler was started")
                .clearance
                .clone()
        };
        let resumed_at = |id: &str| {
            RECORDED_RESUMES
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|request| request.mission_id.as_str() == id)
                .expect("the handler was resumed")
                .clearance
                .clone()
        };

        start(mission.clone()).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;
        assert_eq!(started_at(&mission), "field");
        resume(mission.clone()).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;
        assert_eq!(resumed_at(&mission), "field");

        // Lowered between launches: the next resume and the next start carry it.
        let now = state.clock.now() as f64;
        state
            .intake
            .put_clearance_grant(&ClearanceGrant::lower("007", "G", "desk", "ops", now))
            .unwrap();
        resume(mission.clone()).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;
        assert_eq!(resumed_at(&mission), "desk");
        start(other.clone()).await;
        wait_for_state(&state, &other, MissionState::Blocked).await;
        assert_eq!(started_at(&other), "desk");

        // Removed: a resume takes the configured clearance back.
        state.intake.remove_clearance_grant("G", "007").unwrap();
        resume(mission.clone()).await;
        wait_for_state(&state, &mission, MissionState::Blocked).await;
        assert_eq!(resumed_at(&mission), "field");

        for id in [&mission, &other] {
            finalize_mission_resources(&state, id, true, false)
                .await
                .unwrap_or_else(|error| panic!("finalize failed: {:?}", error.1.0.error));
        }
        state.stopping.store(true, Ordering::Release);
    }

    use crate::directorates::q::secret_kind::testing::revoked_for;

    /// Every regular file under `root` whose bytes contain `needle`. A FIFO is skipped: opening
    /// one to read waits for a writer.
    fn files_holding(root: &Path, needle: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    pending.push(path);
                } else if kind.is_file()
                    && fs::read(&path).is_ok_and(|bytes| {
                        bytes
                            .windows(needle.len())
                            .any(|window| window == needle.as_bytes())
                    })
                {
                    found.push(path);
                }
            }
        }
        found
    }

    fn credential_loadouts() -> crate::directorates::q::LoadoutCatalog {
        crate::directorates::q::LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, "[loadout.007]\nsecrets = [\"forge-token\", \"release-token\"]\n\n\
         [secret.release-token]\nenv = \"RELEASE_TOKEN\"\ngreen_ink = true\nkinds = [\"release\"]\n")
            .unwrap()
            .into_builder().default_secret_provider("fake-secrets").build()
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_run_gets_its_leased_credentials_and_a_green_ink_one_only_with_an_approval() {
        let root = tempfile::tempdir().unwrap();
        let theater_root = tempfile::tempdir().unwrap();
        fs::create_dir_all(theater_root.path().join("work")).unwrap();
        let (mut state, _) = remote_hands_state(root.path(), theater_root.path(), phone());
        let mission_id = format!("credentials-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "release the build".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        state
            .missions
            .lock()
            .unwrap()
            .record_loadouts(&mission_id, &["007".to_owned()])
            .unwrap();
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(credential_loadouts())
            .build();
        let recorded = |starts: bool| {
            if starts {
                RECORDED_STARTS
                    .lock()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|request| request.mission_id.as_str() == mission_id)
                    .map(|request| request.environment.clone())
            } else {
                RECORDED_RESUMES
                    .lock()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|request| request.mission_id.as_str() == mission_id)
                    .map(|request| request.environment.clone())
            }
            .expect("the handler was called")
        };

        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.clone()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let environment = recorded(true);
        assert_eq!(environment["FORGE_TOKEN"], "fake-forge-token-0451");
        assert!(
            !environment.contains_key("RELEASE_TOKEN"),
            "a green ink credential waits for its approval"
        );
        for place in [root.path(), theater_root.path()] {
            assert!(
                files_holding(place, "fake-forge-token").is_empty(),
                "no lease value is written on the Station or the Theater"
            );
        }
        let leased: Vec<_> = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "credential")
            .collect();
        assert_eq!(leased.len(), 1);
        assert_eq!(leased[0].detail[TimelineDetailKey::Secrets], "forge-token");

        // An approval of another kind does not unlock it; a release approval does, once.
        let now = state.clock.now() as f64;
        let run = RunId::try_new("provider-id-remote").unwrap();
        let file_and_approve = |kind: &str, target: &str, until: f64| {
            let request = crate::directorates::registry::approvals::ApprovalRequest::try_new(
                "G",
                MissionId::try_new(&mission_id).unwrap(),
                run.clone(),
                "007",
                crate::ActionScope::try_new(kind, target).unwrap(),
                "ship it",
                kind,
                &Default::default(),
            )
            .unwrap()
            .expiring(now, Duration::from_secs(600));
            state.intake.request_approval(&request).unwrap();
            state
                .intake
                .decide_approval(
                    "G",
                    &request.id,
                    &crate::Ruling::approve("operator", 1, now, until),
                )
                .unwrap();
            request
        };
        file_and_approve("push", "origin:refs/heads/main", now + 600.0);
        let resume = |state: DaemonState| {
            let mission_id = mission_id.clone();
            async move {
                let _ = resume_mission(
                    State(state.clone()),
                    axum::extract::Path(mission_id.clone()),
                    Json(ResumeMission {
                        message: Some("carry on".to_owned()),
                        environment: BTreeMap::new(),
                    }),
                )
                .await
                .unwrap_or_else(|error| panic!("resume failed: {:?}", error.1.0.error));
                wait_for_state(&state, &mission_id, MissionState::Blocked).await;
            }
        };
        resume(state.clone()).await;
        assert!(!recorded(false).contains_key("RELEASE_TOKEN"));

        // An approval that lasts for ages still leases for at most an hour.
        let release = file_and_approve("release", "tag v1.0.0", 1.0e300);
        resume(state.clone()).await;
        let environment = recorded(false);
        assert_eq!(environment["RELEASE_TOKEN"], "fake-release-token-0451");
        assert_eq!(environment["FORGE_TOKEN"], "fake-forge-token-0451");
        let leased = state.intake.timeline_events("G").unwrap();
        assert!(leased.iter().any(|event| {
            event.kind == "credential"
                && event.detail.get(TimelineDetailKey::Approval) == Some(&release.id)
                && event.detail[TimelineDetailKey::Secrets] == "forge-token,release-token"
        }));

        // Single use: the same approval does not lease it again.
        resume(state.clone()).await;
        assert!(!recorded(false).contains_key("RELEASE_TOKEN"));

        // Ending the Mission revokes what is still leased.
        let before = revoked_for(&mission_id);
        finalize_mission_resources(&state, &mission_id, true, false)
            .await
            .unwrap_or_else(|error| panic!("finalize failed: {:?}", error.1.0.error));
        assert_eq!(revoked_for(&mission_id), before + 1);
        assert!(state.station.credentials.issued_for(&mission_id).is_empty());
        for place in [root.path(), theater_root.path()] {
            assert!(files_holding(place, "fake-release-token").is_empty());
        }
        state.stopping.store(true, Ordering::Release);
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_mission_runs_in_a_theater_made_for_it_which_is_gone_once_the_mission_is_done() {
        use crate::directorates::m::theaters::{AgentMode, EphemeralAccess};
        let root = tempfile::tempdir().unwrap();
        let made_root = tempfile::tempdir().unwrap();
        let mut state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-recorder\"\n",
        );
        fs::write(
            root.path().join("operations.toml"),
            "[operation.G]\ntheater = \"scratch\"\n",
        )
        .unwrap();
        state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());
        let template = Theater::new(
            "scratch",
            TheaterAccess::Ephemeral(
                EphemeralAccess::new("mock-maker")
                    .setting("root", made_root.path().to_string_lossy().into_owned())
                    .keeping_failed(1, 24),
            ),
        )
        .agents(AgentMode::RemoteHands)
        .workdir("/work");
        let mut theaters = Theaters::default();
        theaters.insert(template).unwrap();
        state.transports = Arc::new(Transports::build(&theaters, &state.plugins));
        let missions: Vec<String> = ["done", "failed-1", "failed-2"]
            .iter()
            .map(|name| format!("ephemeral-{name}-{}", std::process::id()))
            .collect();
        for mission in &missions {
            state
                .missions
                .lock()
                .unwrap()
                .create(
                    MissionId::try_new(mission).unwrap(),
                    Some("G".to_owned()),
                    "work in a clean Theater".to_owned(),
                    Some("007".to_owned()),
                    None,
                )
                .unwrap();
        }
        let run = |state: DaemonState, mission: String, end: MissionState| async move {
            let _ = start_mission(
                State(state.clone()),
                axum::extract::Path(mission.clone()),
                Json(StartMission {
                    working_directory: None,
                    initial_context: Vec::new(),
                    environment: BTreeMap::new(),
                }),
            )
            .await
            .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
            wait_for_state(&state, &mission, MissionState::Blocked).await;
            let theater = state
                .missions
                .lock()
                .unwrap()
                .operation(&mission)
                .and_then(|manifest| manifest.theater_id)
                .unwrap();
            let environment = RECORDED_STARTS
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|request| request.mission_id.as_str() == mission)
                .map(|request| request.environment.clone())
                .unwrap();
            let (failed, written) = call_theater_tool(
                &environment,
                "fs_write",
                serde_json::json!({"path": "hello.txt", "content": "made for one Mission\n"}),
            )
            .await;
            assert!(!failed, "{written}");
            finalize_mission_resources(&state, &mission, true, false)
                .await
                .unwrap_or_else(|error| panic!("finalize failed: {:?}", error.1.0.error));
            let mut book = state.missions.lock().unwrap();
            if end == MissionState::Done {
                book.transition(&mission, MissionState::Working).unwrap();
            }
            book.transition(&mission, end).unwrap();
            theater
        };

        // The first Mission gets a Theater of its own, and its work lands there.
        let first = run(state.clone(), missions[0].clone(), MissionState::Done).await;
        assert_eq!(first, format!("scratch-{}", missions[0]));
        assert_eq!(
            crate::station::transports::testing::memory_of(&made_root.path().join(&first))
                .file("/work/hello.txt")
                .as_deref(),
            Some(b"made for one Mission\n".as_slice())
        );
        let made = state.transports.summary(&first, true).unwrap();
        assert_eq!(made.made_for.as_deref(), Some(missions[0].as_str()));
        assert!(!root.path().join("checkout/hello.txt").exists());

        // Done: the next sweep destroys it.
        ephemeral::sweep(&state);
        assert!(
            !made_root.path().join(&first).exists(),
            "the Theater is gone"
        );
        assert!(state.transports.theater(&first).is_none());

        // Failed Missions' Theaters are kept for inspection, at most one here: the newest.
        let older = run(state.clone(), missions[1].clone(), MissionState::Failed).await;
        let newer = run(state.clone(), missions[2].clone(), MissionState::Failed).await;
        ephemeral::sweep(&state);
        assert!(!made_root.path().join(&older).exists());
        assert!(made_root.path().join(&newer).exists());
        assert!(
            crate::station::transports::testing::memory_of(&made_root.path().join(&newer))
                .file("/work/hello.txt")
                .is_some(),
            "what a kept Theater's Mission wrote is still there"
        );

        // A Station that restarts adopts what the provider still lists.
        state.transports = Arc::new(Transports::build(&theaters, &state.plugins));
        assert!(state.transports.theater(&newer).is_none());
        ephemeral::sweep(&state);
        let adopted = state.transports.summary(&newer, true).unwrap();
        assert_eq!(adopted.made_for.as_deref(), Some(missions[2].as_str()));
        assert!(
            made_root.path().join(&newer).exists(),
            "a kept Theater stays"
        );
        state.stopping.store(true, Ordering::Release);
    }

    /// Ticks the drip harness emits before it completes, one every [`DRIP_INTERVAL`].
    pub(super) const DRIP_TICKS: u32 = 60;
    pub(super) const DRIP_INTERVAL: Duration = Duration::from_millis(50);

    /// The highest tick a drip harness may say, by the `AI6_DRIP_HOLD` value it was started with;
    /// one started without it says them all. A test raises it as it needs the harness to have got
    /// further, so how far it has got never depends on how fast the machine runs.
    pub(super) static DRIP_HOLDS: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());

    /// A harness that says `tick N` for N in 1 through [`DRIP_TICKS`] at a steady pace and
    /// then completes, whoever is listening.
    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-drip", name = "Mock Drip", crate = crate::guatiao)]
    struct MockDripHandler;

    impl AgentHandler for MockDripHandler {
        fn start(
            &self,
            request: AgentStart,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let hold = request.environment.get("AI6_DRIP_HOLD").cloned();
            RECORDED_STARTS.lock().unwrap().push(request);
            // Each start is a new Run, so a later run can be told apart.
            static STARTS: AtomicUsize = AtomicUsize::new(0);
            let start = STARTS.fetch_add(1, Ordering::Relaxed);
            Ok(DripRun::new(
                RunId::try_new(format!("provider-id-drip-{start}"))
                    .map_err(|error| test_provider_error(&error.to_string()))?,
                hold,
            )
            .into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Ok(DripRun::new(request.run_id, None).into_object())
        }
    }

    struct DripRun {
        run_id: RunId,
        next: Mutex<(u32, std::time::Instant)>,
        hold: Option<String>,
    }

    impl DripRun {
        fn new(run_id: RunId, hold: Option<String>) -> Self {
            Self {
                run_id,
                hold,
                next: Mutex::new((1, std::time::Instant::now() + DRIP_INTERVAL)),
            }
        }
    }

    impl AgentSession for DripRun {
        fn session_id(&self) -> Result<Option<String>, ProviderError> {
            Ok(Some(self.run_id.to_string()))
        }

        fn send_message(&self, _message: AgentMessage) -> Result<(), ProviderError> {
            Ok(())
        }

        fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
            let mut next = self.next.lock().unwrap();
            let (tick, due) = *next;
            if tick > DRIP_TICKS + 1 {
                drop(next);
                std::thread::sleep(Duration::from_millis(10));
                return Ok(None);
            }
            let held = self.hold.as_ref().is_some_and(|hold| {
                tick > DRIP_HOLDS
                    .lock()
                    .unwrap()
                    .get(hold)
                    .copied()
                    .unwrap_or(u32::MAX)
            });
            if held {
                drop(next);
                std::thread::sleep(Duration::from_millis((timeout_ms as u64).min(10)));
                return Ok(None);
            }
            let wait = due.saturating_duration_since(std::time::Instant::now());
            if wait > Duration::from_millis(timeout_ms as u64) {
                drop(next);
                std::thread::sleep(Duration::from_millis(timeout_ms as u64));
                return Ok(None);
            }
            std::thread::sleep(wait);
            *next = (tick + 1, due + DRIP_INTERVAL);
            let (kind, text) = if tick > DRIP_TICKS {
                ("completed", "all ticks said".to_owned())
            } else {
                ("text", format!("tick {tick}"))
            };
            Ok(Some(AgentEvent {
                kind: kind.to_owned(),
                text: Some(text),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            }))
        }

        fn interrupt(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        fn close(&self) -> Result<(), ProviderError> {
            Ok(())
        }
    }

    /// Serves a runner with the mock providers until the returned sender is dropped.
    pub(super) async fn start_test_runner(state_dir: &Path) -> tokio::sync::oneshot::Sender<()> {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let config = crate::station::runner::RunnerConfig::new(state_dir);
        tokio::spawn(crate::station::runner::serve_with_plugins(
            config,
            Arc::new(test_plugins()),
            async move {
                let _ = stopped.await;
            },
        ));
        for _ in 0..500 {
            if crate::station::runner::RunnerInfo::read(state_dir).is_ok() {
                return stop;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the runner did not start");
    }

    /// A Station whose own host runs a runner, with Mission `mission-1` queued for the drip
    /// harness and its Mission book on disk, as a restarted Station finds it.
    fn runner_station(root: &Path, runner_dir: &Path) -> DaemonState {
        let mut state = test_state(root, "", "[agent.007]\nhandler = \"mock-drip\"\n");
        let book = root.join("missions.json");
        let mut missions = MissionStore::open(&book).unwrap();
        if missions.get("mission-1").is_none() {
            missions
                .create(
                    MissionId::try_new("mission-1").unwrap(),
                    Some("G".to_owned()),
                    "say every tick".to_owned(),
                    Some("007".to_owned()),
                    None,
                )
                .unwrap();
        }
        let recovered = recover_startup_missions(&mut missions).unwrap();
        state.missions = Arc::new(Mutex::new(missions));
        state.startup_recovery = Arc::new(Mutex::new(recovered));
        let mut theaters = Theaters::default();
        theaters
            .insert(
                Theater::new(LOCAL_THEATER, TheaterAccess::Local).runner(
                    crate::RunnerSettings::default()
                        .state_dir(runner_dir.to_string_lossy().into_owned())
                        // The test's own runner serves; never start this test binary as one.
                        .command(root.join("no-runner-command").to_string_lossy()),
                ),
            )
            .unwrap();
        state.transports = Arc::new(Transports::build(&theaters, &plugins::Plugins::scan(&[])));
        state
    }

    /// The tick numbers among `events`, and whether the Run completed.
    pub(super) fn ticks(events: &[AgentEvent]) -> (Vec<u32>, bool) {
        let ticks = events
            .iter()
            .filter_map(|event| event.text.as_deref()?.strip_prefix("tick ")?.parse().ok())
            .collect();
        (ticks, events.iter().any(|event| event.kind == "completed"))
    }

    /// A harness that is a real process: `sh` printing `tick N` lines, read through the
    /// terminal the Station hands the handler. End of output completes the Run.
    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-lines", name = "Mock Lines", crate = crate::guatiao)]
    struct MockLinesHandler;

    impl AgentHandler for MockLinesHandler {
        fn start(
            &self,
            request: AgentStart,
            terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let script = request
                .environment
                .get("MOCK_LINES_SCRIPT")
                .cloned()
                .unwrap_or_else(|| {
                    "i=1; while [ $i -le 40 ]; do echo \"tick $i\"; i=$((i + 1)); sleep 0.05; done"
                        .to_owned()
                });
            let spec = crate::directorates::q::terminal::Spec {
                argv: vec!["sh".to_owned(), "-c".to_owned(), script],
                cwd: Some(request.working_directory),
                env: Some(request.environment),
                rows: 24,
                cols: 80,
            };
            let terminal = terminal.spawn(
                &spec
                    .to_value()
                    .map_err(|error| test_provider_error(&error.to_string()))?,
            )?;
            Ok(LineRun {
                terminal,
                pending: Mutex::new(Vec::new()),
                done: AtomicBool::new(false),
            }
            .into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Ok(MockRun::new(request.run_id, "completed").into_object())
        }
    }

    struct LineRun {
        terminal: Object<dyn TerminalRun>,
        pending: Mutex<Vec<u8>>,
        done: AtomicBool,
    }

    impl AgentSession for LineRun {
        fn session_id(&self) -> Result<Option<String>, ProviderError> {
            Ok(Some("provider-id-lines".to_owned()))
        }

        fn send_message(&self, _message: AgentMessage) -> Result<(), ProviderError> {
            Ok(())
        }

        fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
            let event = |kind: &str, text: String| AgentEvent {
                kind: kind.to_owned(),
                text: Some(text),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            };
            loop {
                let mut pending = self.pending.lock().unwrap();
                if let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
                    let line: Vec<u8> = pending.drain(..=end).collect();
                    // A wrapped harness's output starts with the wrapper's marker, a terminal
                    // control; a handler reads text without controls, as the real ones do.
                    let line = crate::directorates::q::terminal::strip_controls(
                        &line,
                        crate::bounds::Limit::at(64),
                    );
                    let text = String::from_utf8_lossy(&line).trim().to_owned();
                    return Ok(Some(event("text", text)));
                }
                drop(pending);
                if self.done.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(10));
                    return Ok(None);
                }
                let mut buffer = [0u8; 4096];
                match self.terminal.read(&mut buffer, timeout_ms)? {
                    crate::directorates::q::terminal::READ_TIMED_OUT => return Ok(None),
                    0 => {
                        self.done.store(true, Ordering::Release);
                        return Ok(Some(event("completed", "output ended".to_owned())));
                    }
                    count => self
                        .pending
                        .lock()
                        .unwrap()
                        .extend_from_slice(&buffer[..count as usize]),
                }
            }
        }

        fn interrupt(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        fn close(&self) -> Result<(), ProviderError> {
            self.terminal.kill()
        }
    }

    /// A Station whose Operation `G` is bound to the Theater `box`, a POSIX host reached
    /// through a link the test can drop, with Mission `mission-1` queued for `handler`.
    #[cfg(unix)]
    pub(super) fn shell_station(
        root: &Path,
        theater: Theater,
        handler: &str,
        runner_dir: Option<&Path>,
    ) -> (DaemonState, Arc<AtomicBool>, Arc<AtomicUsize>) {
        let mut state = test_state(root, "", &format!("[agent.007]\nhandler = \"{handler}\"\n"));
        fs::write(
            root.join("operations.toml"),
            "[operation.G]\ntheater = \"box\"\n",
        )
        .unwrap();
        state.roster = Arc::new(Roster::read_dir(root).unwrap());
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let shell = crate::station::transports::testing::ShellTransport::new(&home, runner_dir);
        let (link, forwards) = (shell.link(), shell.forwards());
        let mut theaters = Theaters::default();
        theaters.insert(theater.clone()).unwrap();
        state.transports = Arc::new(
            Transports::build(&theaters, &plugins::Plugins::scan(&[]))
                .transport(theater, Box::new(shell)),
        );
        (state, link, forwards)
    }

    /// Collects the Mission's events until it completes, dropping the link for a while once
    /// `drop_after` ticks have arrived.
    #[cfg(unix)]
    async fn ticks_across_a_dropped_link(
        state: &DaemonState,
        link: &AtomicBool,
        drop_after: usize,
        outage: Duration,
    ) -> (Vec<u32>, bool) {
        let mut events = Vec::new();
        let mut dropped = false;
        tokio::time::timeout(Duration::from_secs(30), async {
            while !ticks(&events).1 {
                if !dropped && ticks(&events).0.len() >= drop_after {
                    dropped = true;
                    link.store(true, Ordering::Release);
                    tokio::time::sleep(outage).await;
                    link.store(false, Ordering::Release);
                }
                if let Some(event) = pop_event(state, "mission-1") {
                    events.push(event);
                } else {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the Run did not complete: {:?}", ticks(&events).0));
        ticks(&events)
    }
}
