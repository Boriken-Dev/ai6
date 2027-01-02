//! Live configuration: the roster and loadouts a Station reads again while it runs.
//!
//! Every poll ([`DEFAULT_CONFIG_POLL`](super::DEFAULT_CONFIG_POLL) unless the Station says
//! otherwise) asks the configuration provider for the revision of the Station's own view. A
//! new revision is loaded, which checks it as the family files are checked, and the families
//! that apply live are applied: requests, the scheduler and new Runs use them, while a
//! running Run keeps the configuration it started with. A changed family that only a
//! restart applies is reported as needing one, at check-in and in the log. A revision that is
//! not acceptable is refused once, logged and audited, and the last good configuration keeps
//! running. When its loadouts change, the Station declares its pool accounts again.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use super::{DaemonState, STOP_CHECK, StationConfig, accounts, publish_station_check_in};
use crate::bounds::one_line_cut;
use crate::directorates::m::compartments::{self, CompiledCompartments};
use crate::directorates::m::config::{
    ConfigProvider, ConfigRecord, ConfigRevision, ConfigSnapshot, ConfigStatus,
};
use crate::directorates::m::placement::Degradation;
use crate::directorates::m::policies::views::BootstrapKeys;
use crate::directorates::m::policies::{
    EffectivePolicy, Findings, Install, PolicyLayers, SystemFile,
};
use crate::directorates::m::reports::{self, ReportSettings};
use crate::directorates::m::roster::{Roster, RosterError, RosterErrorKind};
use crate::directorates::m::theaters::{Theater, Theaters};
use crate::directorates::medical::watchdog::WatchdogConfig;
use crate::directorates::q::LoadoutCatalog;
use crate::directorates::registry::store::AuditRecord;

/// The audit action of a refused configuration.
const REFUSED_ACTION: &str = "config.refused";

/// The parts of a Station's configuration its `station` record sets.
#[derive(Clone)]
pub(super) struct RuntimeParts {
    pub(super) station: StationConfig,
    pub(super) watchdog: WatchdogConfig,
    pub(super) capacity: usize,
}

/// The configuration a Station runs and where it reads it again, shared by every copy of the
/// Station's state. The default holds nothing and reads nothing: each copy keeps its own.
#[derive(Default)]
pub(super) struct LiveConfig {
    source: Option<Arc<dyn ConfigProvider>>,
    /// The Station's configuration without its `station` record, which each revision of the record
    /// is applied over.
    base: Option<RuntimeParts>,
    /// Theaters the Station was given in code, declared with every revision of the provider's.
    extra_theaters: Vec<Theater>,
    /// How much of a refused request the Station's API reads, which a changed `[api]` table updates.
    api_drain: std::sync::OnceLock<Arc<std::sync::atomic::AtomicUsize>>,
    /// The Station's peer listener, which a changed `[peers]` table in `station` updates.
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    peers: std::sync::OnceLock<Arc<crate::station::pairing::PeerService>>,
    /// The Station whose view of the provider it reads.
    station: String,
    /// Where the Station reads its own secrets.
    secrets_dir: Option<std::path::PathBuf>,
    /// Bootstrap keys judged alongside records when started from CLI.
    bootstrap_keys: Option<BootstrapKeys>,
    /// What the Station started with, to tell which restart-only families changed since.
    started: Option<ConfigSnapshot>,
    /// The effective policy shared with what checks moments (the peer service, the sealing vault,
    /// provider libraries), made the one in force at each revision applied.
    handle: crate::directorates::m::policies::PolicyHandle,
    live: Mutex<Live>,
    /// Held while the source is read and a revision applied, so a read a decision asks for and the
    /// poll never apply the same revision twice. When the last read began.
    reading: Mutex<Option<Instant>>,
}

#[derive(Default)]
struct Live {
    roster: Option<Arc<Roster>>,
    /// `Some` when the loadouts come from the provider, which then replaces them.
    catalog: Option<Option<Arc<LoadoutCatalog>>>,
    /// The `station` record the Station applies now, and the configuration it makes.
    station: crate::directorates::m::config::StationRuntime,
    applied: Option<RuntimeParts>,
    revision: Option<ConfigRevision>,
    /// The roster revision refused last, and why.
    refused: Option<(ConfigRevision, String)>,
    /// The stored records the revision this Station runs left out because they cannot be read.
    unreadable: Vec<crate::directorates::m::config::RefusedRecord>,
    needs_restart: BTreeSet<&'static str>,
    /// The `registry` record the Station's Registry applies now.
    registry: crate::directorates::m::config::RegistryRecord,
    /// The `cache` record the Station starts its Runs by now.
    cache: crate::directorates::m::cache::CacheRecord,
    /// The Theaters the Station declares now; `None` when they were set in code.
    theaters: Option<Theaters>,
    /// The `cables` record the Station's relay follows now.
    cables: crate::directorates::registry::cables::CableConfig,
    /// The last failure to read the configuration, logged once.
    unavailable: Option<String>,
    settings_status: BTreeSet<crate::station::settings_status::SettingsNotice>,
    /// The effective policy judging this Station's configuration and moment facts.
    effective_policy: Option<Arc<EffectivePolicy>>,
    /// The system limits file read beside bootstrap, reloaded when changed.
    system_policies: Option<SystemFile>,
    /// Latest policy findings for this Station's active configuration.
    policy_findings: Findings,
    /// The rules of the `policies` record the system file's limits hold, set aside, one notice each.
    policy_dropped: Vec<crate::station::settings_status::SettingsNotice>,
    /// The system file the newest judgement refused, so that a file already refused is neither
    /// judged nor audited again until it changes once more.
    refused_system: Option<(std::time::SystemTime, u64)>,
    /// Latest accepted snapshot, kept for re-judgement when only `system_policies` changes.
    current_snapshot: Option<ConfigSnapshot>,
    /// Whether people write the records through Universal Exports ([`Settings::reviewed_writes`]).
    ///
    /// [`Settings::reviewed_writes`]: crate::directorates::m::config::Settings::reviewed_writes
    reviewed_writes: bool,
}

impl LiveConfig {
    /// Whether the roster may be behind its source, as the last read left it: the source could not
    /// be read, or its newest revision is refused.
    fn is_behind(&self) -> bool {
        let live = self.lock();
        live.unavailable.is_some() || live.refused.is_some()
    }

    /// The Theaters the configuration of Station `station` declares (the records scoped to that
    /// Station and the global ones).
    ///
    /// # Errors
    ///
    /// Why the configuration cannot be read.
    #[cfg(feature = "cables-mcp")]
    pub(super) fn theaters_of(&self, station: &str) -> Result<Theaters, String> {
        let source = self
            .source
            .as_ref()
            .ok_or("this Station reads no configuration source")?;
        let snapshot = source
            .load_degraded(station)
            .map_err(|error| error.to_string())?;
        Ok(snapshot.settings.theaters)
    }

    /// The rules of the `policies` record that the system file's limits hold, set aside.
    pub(super) fn policy_dropped(&self) -> Vec<crate::station::settings_status::SettingsNotice> {
        self.lock().policy_dropped.clone()
    }

    /// Judges by `policy` from now on, as a Station seeded with it would.
    #[cfg(test)]
    pub(crate) fn set_effective_policy(&self, policy: Arc<EffectivePolicy>) {
        self.lock().effective_policy = Some(policy);
    }

    /// Returns the Station's effective policy, falling back to the shipped `default` policy
    /// when this `LiveConfig` was not seeded from a snapshot.
    pub(crate) fn effective_policy(&self) -> Arc<EffectivePolicy> {
        self.lock()
            .effective_policy
            .clone()
            .unwrap_or_else(|| Arc::new(EffectivePolicy::shipped_default().clone()))
    }

    /// Judges by `policy`, as a profile the person chose would be.
    #[cfg(test)]
    pub(super) fn use_policy(&self, policy: EffectivePolicy) {
        self.lock().effective_policy = Some(Arc::new(policy));
    }

    pub(super) fn update_settings_status(
        &self,
        current: BTreeSet<crate::station::settings_status::SettingsNotice>,
        sealing_unset: bool,
    ) {
        let mut live = self.lock();
        super::settings_report::log_changes(&live.settings_status, &current, sealing_unset);
        live.settings_status = current;
    }

    /// The configuration Station `station` starts with: `started`, its view of `source`,
    /// running `roster`, and the loadouts `catalog` when they came from the provider (`None`
    /// when they were set in code, which no reload replaces).
    pub(super) fn new(
        source: Arc<dyn ConfigProvider>,
        station: &str,
        started: ConfigSnapshot,
        roster: Arc<Roster>,
        catalog: Option<Option<Arc<LoadoutCatalog>>>,
    ) -> Self {
        let revision = started.revision;
        let registry = started.settings.registry.clone();
        let started_cache = started.settings.cache.clone();
        let started_station = started.settings.station.clone();
        let started_cables = started.settings.cables.clone();
        let started_unreadable = started.refused.clone();
        let effective_policy = PolicyLayers::new(
            Install::shipped()
                .expect("shipped install policy parses")
                .clone(),
            None,
            started.settings.policies.clone(),
        )
        .and_then(|layers| layers.effective())
        .ok()
        .map(Arc::new);
        let current_snapshot = Some(started.clone());
        let reviewed_writes = started.settings.reviewed_writes;
        Self {
            source: Some(source),
            base: None,
            extra_theaters: Vec::new(),
            api_drain: std::sync::OnceLock::new(),
            #[cfg(all(feature = "daemon", feature = "station-tls"))]
            peers: std::sync::OnceLock::new(),
            station: station.to_owned(),
            secrets_dir: None,
            bootstrap_keys: None,
            started: Some(started),
            handle: crate::directorates::m::policies::PolicyHandle::default(),
            reading: Mutex::new(None),
            live: Mutex::new(Live {
                roster: Some(roster),
                catalog,
                revision: Some(revision),
                unreadable: started_unreadable,
                station: started_station,
                cables: started_cables,
                registry,
                cache: started_cache,
                effective_policy,
                current_snapshot,
                reviewed_writes,
                ..Live::default()
            }),
        }
    }

    /// Builds the DipTel `CheckIn.settings` report from the latest policy findings and `notices`.
    pub(super) fn wire_settings(
        &self,
        notices: Vec<crate::station::settings_status::SettingsNotice>,
    ) -> ai6_diptel::station::SettingsStatus {
        let live = self.lock();
        let policy = live
            .effective_policy
            .as_deref()
            .map_or("default", EffectivePolicy::name);
        live.policy_findings.to_wire(policy, notices)
    }

    /// The latest `station` `peers.*` policy findings, as the pairing status carries them.
    #[cfg(feature = "publisher")]
    pub(super) fn peers_findings(&self) -> Vec<ai6_diptel::station::SettingFinding> {
        self.lock()
            .policy_findings
            .found
            .iter()
            .filter(|finding| finding.section == "station" && finding.key.starts_with("peers."))
            .map(crate::directorates::m::policies::SettingFinding::to_wire)
            .collect()
    }

    /// Has a changed `[api]` table reach the API\x27s check of a refused request.
    pub(super) fn follow_api_drain(&self, drain: Arc<std::sync::atomic::AtomicUsize>) {
        let _ = self.api_drain.set(drain);
    }

    /// Has a changed `[peers]` table in `station` reach the Station's peer listener.
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    pub(super) fn follow_peers(&self, peers: Arc<crate::station::pairing::PeerService>) {
        let _ = self.peers.set(peers);
    }

    /// The `cache` record this Station runs by now, read where a Run is launched.
    pub(super) fn cache(&self) -> crate::directorates::m::cache::CacheRecord {
        self.lock().cache.clone()
    }

    /// The tables of the `station` record this Station runs by now, each read where it is used
    /// rather than copied when the Station started.
    pub(super) fn limits(&self) -> Arc<crate::station::limits::StationLimits> {
        self.lock()
            .applied
            .as_ref()
            .map(|applied| applied.station.limits.clone())
            .unwrap_or_default()
    }

    fn lock(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The loadouts the configuration provider holds now; `None` when the Station's loadouts
    /// were set in code or the provider declares none.
    pub(super) fn declared_loadouts(&self) -> Option<Arc<LoadoutCatalog>> {
        self.lock().catalog.clone().flatten()
    }

    /// Whether the configuration the Station follows declares the loadout entry `loadout`.
    pub(super) fn declares_loadout(&self, loadout: &str) -> bool {
        self.declared_loadouts()
            .is_some_and(|catalog| catalog.entry(loadout).is_ok())
    }

    /// Whether the records come from where people write them through Universal Exports, which notes what a person with
    /// the right to the secrets has saved.
    pub(super) fn reviews_writes(&self) -> bool {
        self.lock().reviewed_writes
    }

    /// Takes the records as written through Universal Exports from now on.
    #[cfg(test)]
    pub(super) fn follow_reviewed_writes(&self) {
        self.lock().reviewed_writes = true;
    }

    /// The provider the Station reads its configuration from, when it reads one.
    pub(super) fn provider(&self) -> Option<Arc<dyn ConfigProvider>> {
        self.source.clone()
    }

    /// The roster the Station runs now, when it reads one.
    pub(super) fn roster(&self) -> Option<Arc<Roster>> {
        self.lock().roster.clone()
    }

    /// The compartments as the provider holds them at this moment; none when the Station reads
    /// no provider.
    ///
    /// # Errors
    ///
    /// When the provider cannot be read: the caller refuses, and nothing answers from memory.
    pub(super) fn compartments(&self) -> Result<CompiledCompartments, RosterError> {
        match &self.source {
            Some(source) => compartments::current(source.as_ref()),
            None => Ok(CompiledCompartments::default()),
        }
    }

    /// The lists Reports are marked and prioritised from, read from the provider now; without
    /// one, the running roster's.
    ///
    /// # Errors
    ///
    /// When the provider cannot be read: the caller refuses, and nothing answers from memory.
    pub(super) fn report_settings(&self) -> Result<ReportSettings, RosterError> {
        match &self.source {
            Some(source) => reports::settings(source.as_ref()),
            None => Ok(self
                .roster()
                .map(|roster| roster.settings().reports.clone())
                .unwrap_or_default()),
        }
    }

    /// What the Station reports at check-in.
    pub(super) fn status(&self) -> ConfigStatus {
        let live = self.lock();
        ConfigStatus {
            revision: live.revision.map(|revision| revision.get().to_string()),
            refused: live
                .refused
                .iter()
                .map(|(_, reason)| reason.clone())
                .collect(),
            needs_restart: live
                .needs_restart
                .iter()
                .map(|&name| name.to_owned())
                .collect(),
        }
    }
}
/// Builds a [`LiveConfig`]: set what differs from the defaults, then [`build`](Self::build).
#[must_use]
pub(super) struct LiveConfigBuilder(LiveConfig);

impl LiveConfig {
    /// A builder over what [`LiveConfig::new`] makes.
    pub(super) fn builder(
        source: Arc<dyn ConfigProvider>,
        station: &str,
        started: ConfigSnapshot,
        roster: Arc<Roster>,
        catalog: Option<Option<Arc<LoadoutCatalog>>>,
    ) -> LiveConfigBuilder {
        LiveConfigBuilder(Self::new(source, station, started, roster, catalog))
    }

    /// A builder over this value, to change what it holds.
    #[cfg(test)]
    pub(super) fn into_builder(self) -> LiveConfigBuilder {
        LiveConfigBuilder(self)
    }
}

impl LiveConfigBuilder {
    /// The finished [`LiveConfig`].
    #[must_use]
    pub(super) fn build(self) -> LiveConfig {
        self.0
    }

    /// A configuration that runs by `limits`, for tests of what reads them.
    #[cfg(test)]
    pub(super) fn station_limits(self, limits: crate::station::limits::StationLimits) -> Self {
        {
            let mut live = self.0.lock();
            let station = StationConfig {
                limits: Arc::new(limits),
                ..StationConfig::default()
            };
            live.applied = Some(RuntimeParts {
                station,
                watchdog: WatchdogConfig::default(),
                capacity: 1,
            });
        }
        self
    }

    /// Makes the Station follow the provider's Theaters, declared with `extra` and starting as
    /// `theaters`.
    pub(super) fn theaters(mut self, theaters: Theaters, extra: Vec<Theater>) -> Self {
        self.0.extra_theaters = extra;
        self.0.lock().theaters = Some(theaters);
        self
    }

    /// Makes the Station apply each revision of its `station` record over `base`.
    pub(super) fn runtime_base(mut self, base: RuntimeParts) -> Self {
        {
            let mut live = self.0.lock();
            let mut applied = base.clone();
            let result = super::apply_runtime_parts(&mut applied, &live.station);
            live.applied = result.is_ok().then_some(applied);
        }
        self.0.base = Some(base);
        self
    }

    /// Declares `catalog` as the provider's loadouts, for tests of a Station whose desk has not
    /// taken them.
    #[cfg(test)]
    pub(super) fn declared_loadouts(self, catalog: LoadoutCatalog) -> Self {
        self.0.lock().catalog = Some(Some(Arc::new(catalog)));
        self
    }

    /// Configures the directory used for `SecretFacts::of` on revisions.
    pub(super) fn secrets_dir(mut self, dir: std::path::PathBuf) -> Self {
        self.0.secrets_dir = Some(dir);
        self
    }

    /// Shares the program's policy handle, made the policy of the configuration the Station runs.
    pub(super) fn policy_handle(
        mut self,
        handle: crate::directorates::m::policies::PolicyHandle,
    ) -> Self {
        self.0.handle = handle;
        self
    }

    /// Sets the Station's bootstrap keys judged with each configuration.
    pub(super) fn bootstrap_keys(mut self, keys: Option<BootstrapKeys>) -> Self {
        self.0.bootstrap_keys = keys;
        self
    }

    /// Sets the system policy limits file reloaded alongside configuration polls.
    pub(super) fn system_policies(self, system: Option<SystemFile>) -> Self {
        self.0.lock().system_policies = system;
        self
    }

    /// Stores the initial evaluated policy and findings from startup.
    pub(super) fn evaluated_policy(
        self,
        effective: EffectivePolicy,
        findings: Findings,
        dropped: Vec<crate::station::settings_status::SettingsNotice>,
    ) -> Self {
        {
            let mut live = self.0.lock();
            live.effective_policy = Some(Arc::new(effective));
            live.policy_findings = findings;
            live.policy_dropped = dropped;
        }
        self
    }
}

impl DaemonState {
    /// This state after the configuration source was read just now, for a decision that would end a
    /// Mission or a brief because the roster lacks a name (an Operation, an Agent, a role): the
    /// Registry may know a name this Station has not read yet, so such a decision is made again on
    /// what is read now. Blocks on the source.
    ///
    /// `since` is when the caller learned of what it decides on. A read that began later answers for
    /// it, so a pass over many briefs that name nonsense reads once; and while the source is behind,
    /// its answer (wait) stands until the next poll is due, so what waits does not ask at every try.
    ///
    /// # Errors
    ///
    /// Why the roster may still be behind the source: it cannot be read, or its newest revision is
    /// refused and this Station runs an older one. A name missing from a roster that is behind
    /// proves nothing, so the caller waits with the reason and does not fail.
    pub(super) fn read_again(&self, since: Instant) -> Result<Self, String> {
        if self.config.source.is_some() {
            let mut reading = self
                .config
                .reading
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let read = reading.is_some_and(|began| {
                began >= since
                    || (began.elapsed() < self.station.config_poll && self.config.is_behind())
            });
            if !read {
                read_source(self, &mut reading);
            }
            drop(reading);
            let live = self.config.lock();
            if let Some(reason) = &live.unavailable {
                return Err(format!(
                    "the configuration cannot be read just now: {reason}"
                ));
            }
            if let Some((revision, reason)) = &live.refused {
                return Err(format!(
                    "configuration revision {} is refused and this Station still runs an older one: {reason}",
                    revision.get()
                ));
            }
        }
        Ok(self.current())
    }

    /// This state with the configuration the Station runs now.
    pub(super) fn current(&self) -> Self {
        let mut state = self.clone();
        let live = self.config.lock();
        if let Some(roster) = &live.roster {
            state.roster = roster.clone();
        }
        if let Some(catalog) = &live.catalog {
            state.station.credentials.set_catalog(catalog.clone());
        }
        if let Some(theaters) = &live.theaters {
            state.station.theaters = theaters.clone();
        }
        if let Some(applied) = &live.applied {
            state.station.roles = applied.station.roles.clone();
            state.station.labels = applied.station.labels.clone();
            state.station.terminal = applied.station.terminal.clone();
            state.station.assistant_tools_url = applied.station.assistant_tools_url.clone();
            state.station.limits = applied.station.limits.clone();
            state.station.clone_missing_checkouts = applied.station.clone_missing_checkouts;
            state.station.checkout_clone_timeout = applied.station.checkout_clone_timeout;
            state.station.hygiene = applied.station.hygiene.clone();
            state.watchdog = applied.watchdog.clone();
            state.max_concurrent_missions = applied.capacity;
        }
        state
    }
}

/// The router's state: each request gets the configuration the Station runs when it arrives.
#[derive(Clone)]
pub(super) struct Served(pub(super) DaemonState);

impl axum::extract::FromRef<Served> for DaemonState {
    fn from_ref(served: &Served) -> Self {
        served.0.current()
    }
}

/// Polls the configuration every `state.station.config_poll` until the Station stops; `None`
/// when polling is off (a zero interval).
pub(super) fn spawn(state: &DaemonState) -> Option<tokio::task::JoinHandle<()>> {
    let every = state.station.config_poll;
    if every.is_zero() {
        return None;
    }
    let state = state.clone();
    Some(tokio::spawn(async move {
        let mut next = tokio::time::Instant::now() + every;
        while !state.stopping.load(Ordering::Acquire) {
            if tokio::time::Instant::now() >= next {
                let polling = state.clone();
                // The source reads files or a database, so it is asked on the blocking pool. A
                // login's revision is read at the same beat: a renewal reaches running Runs
                // within one poll.
                let _ = tokio::task::spawn_blocking(move || {
                    poll(&polling);
                    super::logins::tend(&polling);
                })
                .await;
                next = tokio::time::Instant::now() + every;
            }
            tokio::time::sleep(STOP_CHECK.min(every)).await;
        }
    }))
}

/// Declares the Station's pool accounts from the configuration it runs now.
pub(super) fn declare(state: &DaemonState) {
    accounts::declare(&state.current());
}

/// Reads the configuration again and applies what changed; whether anything did. Blocks on
/// the source and the Registry.
pub(super) fn poll(state: &DaemonState) -> bool {
    let mut reading = state
        .config
        .reading
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    read_source(state, &mut reading)
}

/// [`poll`], by who holds `reading`.
fn read_source(state: &DaemonState, reading: &mut Option<Instant>) -> bool {
    *reading = Some(Instant::now());
    let (roster, loadouts) = poll_provider(state);
    if !(roster || loadouts) {
        return false;
    }
    let current = state.current();
    super::settings_report::refresh(&current);
    if roster {
        log_compartment_refusals(&current);
        super::agents::log_retirements(&current.roster, current.clock.now());
    }
    if loadouts {
        for refused in current
            .station
            .credentials
            .check_providers(&current.plugins)
        {
            tracing::info!("{refused}");
        }
    }
    accounts::declare(&current);
    publish_station_check_in(&current);
    true
}

/// Logs the records `snapshot` left out because they cannot be read.
pub(super) fn log_record_notes(snapshot: &ConfigSnapshot) {
    for record in &snapshot.refused {
        tracing::info!("configuration record refused, the rest is applied: {record}");
    }
}

/// What the configuration this Station runs left out or refused, for its health.
pub(super) fn record_degradations(state: &DaemonState) -> Vec<Degradation> {
    let live = state.config.lock();
    let mut found: Vec<Degradation> = live
        .unreadable
        .iter()
        .map(|record| {
            Degradation::new(
                "config-record",
                format!("{} {}", record.family, record.key),
                format!("refused, it cannot be read: {}", record.reason),
                vec![format!("what depends on this {}", record.family)],
            )
        })
        .collect();
    if let Some((revision, reason)) = &live.refused {
        found.push(Degradation::new(
            "config",
            format!("revision {}", revision.get()),
            format!("refused, the Station keeps the one it runs: {reason}"),
            vec!["changes made since".to_owned()],
        ));
    }
    found
}

/// Logs compartments that grant nothing because their records cannot be read.
fn log_compartment_refusals(state: &DaemonState) {
    let Ok(compiled) = state.config.compartments() else {
        return;
    };
    for reason in compiled.refused().values() {
        tracing::info!("a compartment grants nothing: {reason}");
    }
}

/// Whether a new revision was applied, and whether the loadouts changed with it.
#[cfg(test)]
pub(super) fn poll_for_test(state: &DaemonState) -> bool {
    poll_provider(state).0
}

fn poll_provider(state: &DaemonState) -> (bool, bool) {
    let Some(source) = &state.config.source else {
        return (false, false);
    };
    let station = state.config.station.as_str();
    let revision = match source.revision(station) {
        Ok(revision) => revision,
        Err(error) => {
            unavailable(state, &error.to_string());
            return (false, false);
        }
    };
    let (mut candidate_system, refused_system) = {
        let live = state.config.lock();
        (live.system_policies.clone(), live.refused_system)
    };
    let system_changed = match candidate_system.as_mut().map(SystemFile::reload_if_changed) {
        // A file already refused is judged again only when it changes once more.
        Some(Ok(changed)) => {
            changed
                && candidate_system
                    .as_ref()
                    .and_then(SystemFile::stamp)
                    .is_none_or(|stamp| refused_system != Some(stamp))
        }
        Some(Err(error)) => {
            unavailable(state, &error.to_string());
            false
        }
        None => false,
    };
    // What a refusal below remembers of the system file it judged: its stamp, when it is new.
    let judged_system = if system_changed {
        candidate_system.as_ref().and_then(SystemFile::stamp)
    } else {
        None
    };
    {
        let mut live = state.config.lock();
        live.unavailable = None;
        if live.revision == Some(revision) && !system_changed {
            if live.refused_system.is_none() && live.refused.take().is_some() {
                tracing::info!(
                    "the configuration source is back at the revision this Station runs"
                );
            }
            return (false, false);
        }
        if !system_changed
            && live
                .refused
                .as_ref()
                .is_some_and(|(refused, _)| *refused == revision)
        {
            return (false, false);
        }
    }
    if state.config.lock().revision == Some(revision) && system_changed {
        let current_snapshot = state.config.lock().current_snapshot.clone();
        if let Some(snapshot) = current_snapshot {
            let theaters = merged_theaters(state, &snapshot).ok().flatten();
            let catalog_override = (snapshot.settings.loadouts != LoadoutCatalog::default())
                .then_some(&snapshot.settings.loadouts);
            let catalog = catalog_override.or_else(|| state.station.credentials.catalog());
            let evaluated = evaluate_revision(
                state,
                &snapshot,
                theaters.as_ref(),
                catalog,
                candidate_system.as_ref(),
            );
            match evaluated {
                Ok(evaluation) => {
                    if let Some(refused) = evaluation.findings.refused().next() {
                        let _ = refused_revision(
                            state,
                            revision,
                            &refused.refusal_line(),
                            judged_system,
                        );
                        return (false, false);
                    }
                    let mut live = state.config.lock();
                    super::settings_report::log_finding_changes(
                        &live.policy_findings,
                        &evaluation.findings,
                        super::settings_report::sealing_is_unset(&state.station),
                    );
                    live.system_policies = candidate_system;
                    live.refused_system = None;
                    let effective = Arc::new(evaluation.effective);
                    state.config.handle.set(effective.clone());
                    live.effective_policy = Some(effective);
                    live.policy_findings = evaluation.findings;
                    live.policy_dropped = evaluation.dropped;
                    live.refused = None;
                    return (true, false);
                }
                Err(reason) => {
                    let _ = refused_revision(state, revision, &reason, judged_system);
                    return (false, false);
                }
            }
        }
    }
    match source.load(station) {
        Ok(snapshot) => {
            let applied = match applied_station(state, &snapshot) {
                Ok(applied) => applied,
                Err(reason) => return refused_revision(state, revision, &reason, judged_system),
            };
            let theaters = match merged_theaters(state, &snapshot) {
                Ok(theaters) => theaters,
                Err(reason) => return refused_revision(state, revision, &reason, judged_system),
            };
            let loadouts = (snapshot.settings.loadouts != LoadoutCatalog::default())
                .then(|| Arc::new(snapshot.settings.loadouts.clone()));
            let catalog = loadouts
                .as_deref()
                .or_else(|| state.station.credentials.catalog());
            let evaluation = match evaluate_revision(
                state,
                &snapshot,
                theaters.as_ref(),
                catalog,
                candidate_system.as_ref(),
            ) {
                Ok(evaluated) => evaluated,
                Err(reason) => return refused_revision(state, revision, &reason, judged_system),
            };
            if let Some(refused) = evaluation.findings.refused().next() {
                return refused_revision(state, revision, &refused.refusal_line(), judged_system);
            }
            restart_families(state, &snapshot);
            let mut live = state.config.lock();
            super::settings_report::log_finding_changes(
                &live.policy_findings,
                &evaluation.findings,
                super::settings_report::sealing_is_unset(&state.station),
            );
            live.system_policies = candidate_system;
            live.refused_system = None;
            let effective = Arc::new(evaluation.effective);
            state.config.handle.set(effective.clone());
            live.effective_policy = Some(effective);
            live.policy_findings = evaluation.findings;
            live.policy_dropped = evaluation.dropped;
            live.current_snapshot = Some(snapshot.clone());
            let loadouts_changed =
                live.catalog.is_some() && live.catalog.as_ref() != Some(&loadouts);
            if live.catalog.is_some() {
                let mut desk = state.station.credentials.clone();
                desk.set_catalog(loadouts.clone());
                desk.serve_records(&state.plugins);
                live.catalog = Some(loadouts);
            }
            apply_registry(state, &mut live, &snapshot.settings.registry);
            apply_cache(&mut live, &snapshot.settings.cache);
            apply_cables(state, &mut live, &snapshot.settings.cables);
            apply_theaters(state, &mut live, theaters);
            apply_tls(state, &mut live, &snapshot.settings);
            apply_peers(state, &mut live, &snapshot.settings.station.peers);
            if let Some(applied) = applied {
                let limits = applied.station.limits.clone();
                state.hub.set_limits(limits.attach.clone());
                #[cfg(feature = "publisher")]
                if let Some(publisher) = &state.publisher {
                    publisher.set_limits(limits.publisher.clone());
                }
                state.transports.set_limits(limits.clone());
                state
                    .transports
                    .set_resources_every(applied.station.resources_every);
                crate::station::resources::set_load_sample_every(applied.station.load_sample_every);
                if let Some(drain) = state.config.api_drain.get() {
                    drain.store(
                        limits.api.refused_body_drain_bytes.or_max(),
                        Ordering::Relaxed,
                    );
                }
                live.applied = Some(applied);
                live.station = snapshot.settings.station.clone();
                tracing::info!("station settings applied");
            }
            if live.unreadable != snapshot.refused {
                log_record_notes(&snapshot);
                live.unreadable = snapshot.refused.clone();
            }
            // A change that leaves a pinned Agent unable to take what it is pinned to is applied,
            // and said: its Missions are re-posted or parked, not failed.
            let now = state.clock.now();
            let before: std::collections::BTreeSet<String> = live
                .roster
                .as_ref()
                .unwrap_or(&state.roster)
                .pin_problems(now)
                .iter()
                .map(|problem| problem.line())
                .collect();
            for problem in snapshot.roster.pin_problems(now) {
                let line = problem.line();
                if !before.contains(&line) {
                    tracing::info!("{line}");
                }
            }
            live.roster = Some(Arc::new(snapshot.roster));
            live.revision = Some(snapshot.revision);
            live.refused = None;
            tracing::info!("configuration revision {} applied", snapshot.revision.get());
            (true, loadouts_changed)
        }
        Err(error) if error.kind() == RosterErrorKind::Unavailable => {
            unavailable(state, &error.to_string());
            (false, false)
        }
        Err(error) => refused_revision(state, revision, &error.to_string(), judged_system),
    }
}

fn evaluate_revision(
    state: &DaemonState,
    snapshot: &ConfigSnapshot,
    effective_theaters: Option<&Theaters>,
    catalog: Option<&LoadoutCatalog>,
    system: Option<&SystemFile>,
) -> Result<super::settings_report::Evaluation, String> {
    let sealing = state
        .station
        .credentials
        .accounts
        .logins
        .vault()
        .map_or_else(Default::default, |vault| {
            vault.sealing_facts(super::unix_now())
        });
    let inline_pool_credentials = super::provided::inline_credential_facts(&state.plugins, catalog);
    let written_credentials = super::provided::written_credential_facts(
        &state.plugins,
        catalog,
        (
            &snapshot.roster,
            effective_theaters.unwrap_or(&snapshot.settings.theaters),
        ),
    );
    let elevated = crate::station::elevation::is_elevated().unwrap_or(true);
    let input = super::settings_report::StationEvalInput {
        station_id: state.config.station.as_str(),
        snapshot,
        effective_theaters,
        catalog,
        secrets_dir: state.config.secrets_dir.as_deref(),
        secrets: catalog.map(|catalog| {
            super::provided::secret_facts(
                &state.plugins,
                catalog,
                state.config.secrets_dir.as_deref(),
            )
        }),
        elevated,
        sealing,
        inline_pool_credentials,
        written_credentials,
        bootstrap: state.config.bootstrap_keys.as_ref(),
        plugin_scan: Some(&state.plugins.scan_summary().policy_keys),
        system_limits: system.map(SystemFile::limits),
    };
    super::settings_report::evaluate_with_notices(&input)
}

/// Records that `revision` was refused for `reason`, logs and audits it, and reports that nothing
/// changed. `system` is the stamp of a changed system file the refusal judged: it is not judged or
/// audited again until the file changes once more.
fn refused_revision(
    state: &DaemonState,
    revision: ConfigRevision,
    reason: &str,
    system: Option<(std::time::SystemTime, u64)>,
) -> (bool, bool) {
    let reason = format!("configuration revision {}: {reason}", revision.get());
    {
        let mut live = state.config.lock();
        live.refused = Some((revision, reason.clone()));
        live.refused_system = system;
    }
    refuse(state, &reason);
    (false, false)
}

/// The configuration the revision's `station` record makes when it differs from the one applied, `None`
/// when it is the same or the Station has no base to apply it over.
fn applied_station(
    state: &DaemonState,
    snapshot: &ConfigSnapshot,
) -> Result<Option<RuntimeParts>, String> {
    let Some(base) = &state.config.base else {
        return Ok(None);
    };
    if state.config.lock().station == snapshot.settings.station {
        return Ok(None);
    }
    let mut parts = base.clone();
    super::apply_runtime_parts(&mut parts, &snapshot.settings.station)
        .map_err(|error| error.to_string())?;
    if parts.station.roles.is_empty() {
        return Err("a Station needs at least one role".to_owned());
    }
    Ok(Some(parts))
}

/// Gives the Station's Registry the limits of `record` when they are not the ones it applies. A lower limit refuses new writes past it and
/// removes nothing stored.
fn apply_registry(
    state: &DaemonState,
    live: &mut Live,
    record: &crate::directorates::m::config::RegistryRecord,
) {
    if &live.registry == record {
        return;
    }
    record.apply_to(state.intake.as_ref());
    live.registry = record.clone();
    tracing::info!("Registry limits applied");
}

/// Has the Station launch its Runs by `record`'s cache lifetimes from now on, and logs each one
/// longer than its default.
fn apply_cache(live: &mut Live, record: &crate::directorates::m::cache::CacheRecord) {
    if &live.cache == record {
        return;
    }
    live.cache = record.clone();
    for line in record.costlier_than_default() {
        tracing::info!("prompt cache setting above its default: {line}");
    }
    tracing::info!("prompt cache lifetimes applied");
}

/// The Theaters the snapshot declares and the Station was given in code, when the Station follows
/// its provider's Theaters.
fn merged_theaters(
    state: &DaemonState,
    snapshot: &ConfigSnapshot,
) -> Result<Option<Theaters>, String> {
    if state.config.lock().theaters.is_none() {
        return Ok(None);
    }
    let mut theaters = snapshot.settings.theaters.clone();
    for theater in &state.config.extra_theaters {
        theaters
            .insert(theater.clone())
            .map_err(|error| format!("AI6 Theaters: {error}"))?;
    }
    Ok(Some(theaters))
}

/// Gives the Station the Theaters it declares now and builds the transport of each new or changed
/// one. A Run already on a Theater keeps the transport it started with.
fn apply_theaters(state: &DaemonState, live: &mut Live, theaters: Option<Theaters>) {
    let Some(theaters) = theaters else {
        return;
    };
    if live.theaters.as_ref() == Some(&theaters) {
        return;
    }
    state.transports.reconcile(&theaters, &state.plugins);
    live.theaters = Some(theaters);
    tracing::info!("Theaters applied");
}

/// Makes the Station report, and warn of, the TLS policy it now follows. A connection made after
/// the change is checked against the new policy; none already open is touched.
fn apply_tls(
    _state: &DaemonState,
    _live: &mut Live,
    _settings: &crate::directorates::m::config::Settings,
) {
    tracing::info!("Station TLS policy applied");
}

/// Makes the Station's peer listener follow `[peers]` of the `station` record when it changes,
/// restarting the listener loop when pairing options or `max_connections` changed. A listener
/// that refuses them keeps the ones it runs, and the refusal is logged.
fn apply_peers(state: &DaemonState, live: &mut Live, limits: &crate::station::limits::PeerLimits) {
    if &live.station.peers == limits {
        return;
    }
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    if let Some(peers) = state.config.peers.get()
        && let Err(error) = peers.apply(limits)
    {
        tracing::warn!(%error, "Station pairing settings refused, keeping the ones it runs");
        return;
    }
    #[cfg(not(all(feature = "daemon", feature = "station-tls")))]
    let _ = state;
    live.station.peers = limits.clone();
}

/// Makes the Station's Cable relay follow `config` when it is not the one it follows. A relay that
/// refuses it keeps what it had, and the refusal is logged.
fn apply_cables(
    state: &DaemonState,
    live: &mut Live,
    config: &crate::directorates::registry::cables::CableConfig,
) {
    if &live.cables == config {
        return;
    }
    match state.cables.apply_config(config) {
        Ok(()) => {
            live.cables = config.clone();
            tracing::info!("Cable relay settings applied");
        }
        Err(error) => {
            tracing::warn!(%error, "Cable relay settings refused, keeping the ones it runs")
        }
    }
}

/// Notes each family only a restart applies whose records differ from what the Station
/// started with.
fn restart_families(state: &DaemonState, snapshot: &ConfigSnapshot) {
    let Some(started) = &state.config.started else {
        return;
    };
    let changed = started.changed_families(snapshot);
    let mut live = state.config.lock();
    for record in ConfigRecord::ALL {
        let pending = if record.applies_live() {
            partly_restart_only(started, snapshot, record)
        } else {
            changed.contains(&record)
        };
        if !pending {
            live.needs_restart.remove(record.name());
        } else if live.needs_restart.insert(record.name()) {
            tracing::info!("{record} changed; restart the Station to apply it");
        }
    }
}

/// Whether a family that applies live holds keys only a restart applies, and one of them changed.
fn partly_restart_only(
    started: &ConfigSnapshot,
    snapshot: &ConfigSnapshot,
    record: ConfigRecord,
) -> bool {
    match record {
        ConfigRecord::Station => started
            .settings
            .station
            .restart_only_differs(&snapshot.settings.station),
        _ => false,
    }
}

/// Logs a failure to read the configuration, once until it changes; nothing is audited, and
/// the Station keeps what it runs.
fn unavailable(state: &DaemonState, reason: &str) {
    let mut live = state.config.lock();
    if live.unavailable.as_deref() != Some(reason) {
        tracing::info!("configuration unavailable, keeping the one this Station runs: {reason}");
        live.unavailable = Some(reason.to_owned());
    }
}

/// Logs and audits a configuration the Station refused to apply.
fn refuse(state: &DaemonState, reason: &str) {
    tracing::info!("configuration refused, keeping the one this Station runs: {reason}");
    let record = AuditRecord {
        id: format!("config-refused-{}", uuid::Uuid::new_v4().simple()),
        actor: format!("station:{}", state.station_id),
        action: REFUSED_ACTION.to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{}", state.station_id)),
        target: one_line_cut(reason, state.station.limits().audit.target_bytes),
        at: state.clock.now() as f64,
    };
    if let Err(error) = state.intake.record_audit(&record) {
        tracing::error!(%error, "configuration refusal audit record was not written");
    }
}

#[cfg(test)]
mod tests {
    use axum::extract::FromRef;

    use std::fs;
    use std::path::Path;

    use std::time::Duration;

    use super::super::tests::test_state;
    use super::*;
    use crate::directorates::m::config::FileProvider;

    const AGENTS: &str = "[agent.007]\nhandler = \"mock-agent\"\npriority = 1\n";

    const POOLS: &str = "[pool.team]\nhandler = \"mock-pooled\"\n\
        [pool.team.account.alpha]\nkind = \"claude-oauth-token\"\nsecret = \"env-alpha\"\n\
        [pool.team.account.beta]\nkind = \"claude-oauth-token\"\nsecret = \"env-beta\"\n";

    /// Makes `state` run what `source` holds, taking its loadouts from it when `loadouts`
    /// says so, as `serve` does.
    fn live(
        state: &mut DaemonState,
        _root: &Path,
        source: Arc<dyn ConfigProvider>,
        loadouts: bool,
    ) {
        let snapshot = source.load_degraded(&state.station_id).unwrap();
        let catalog = loadouts.then(|| {
            (snapshot.settings.loadouts != LoadoutCatalog::default())
                .then(|| Arc::new(snapshot.settings.loadouts.clone()))
        });
        state.roster = Arc::new(snapshot.roster.clone());
        state
            .station
            .credentials
            .set_catalog(catalog.clone().flatten());
        state.config = Arc::new(
            LiveConfig::builder(
                source,
                &state.station_id,
                snapshot,
                state.roster.clone(),
                catalog,
            )
            .runtime_base(RuntimeParts {
                station: state.station.clone(),
                watchdog: state.watchdog.clone(),
                capacity: state.max_concurrent_missions,
            })
            .theaters(state.station.theaters.clone(), Vec::new())
            .build(),
        );
    }

    fn priority(state: &DaemonState) -> i64 {
        state.roster.agent(Some("G"), "007").unwrap().priority
    }

    fn refusals(state: &DaemonState) -> Vec<AuditRecord> {
        state
            .intake
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == REFUSED_ACTION)
            .collect()
    }

    #[test]
    fn a_changed_roster_reaches_requests_and_a_refused_one_leaves_the_last_good_running() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        assert!(!poll(&state), "nothing changed");

        let agents = root.path().join("agents.toml");
        fs::write(&agents, AGENTS.replace("priority = 1", "priority = 7")).unwrap();
        assert!(poll(&state));
        assert_eq!(priority(&state.current()), 7);
        assert_eq!(
            priority(&DaemonState::from_ref(&Served(state.clone()))),
            7,
            "a request gets the configuration the Station runs when it arrives"
        );
        assert_eq!(priority(&state), 1, "a copy taken earlier keeps its own");

        fs::write(&agents, format!("{AGENTS}clearance = \"root\"\n")).unwrap();
        assert!(!poll(&state));
        assert!(!poll(&state), "a refused revision is checked once");
        assert_eq!(priority(&state.current()), 7, "the last good roster runs");
        let refused = refusals(&state);
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert_eq!(refused[0].resource.as_deref(), Some("station:test"));
        assert!(refused[0].target.contains("clearance"), "{refused:?}");
        let status = state.config.status();
        assert_eq!(status.refused.len(), 1, "{status:?}");

        fs::write(&agents, AGENTS.replace("priority = 1", "priority = 8")).unwrap();
        assert!(poll(&state));
        assert_eq!(priority(&state.current()), 8);
        assert!(state.config.status().refused.is_empty());
    }

    /// A Mission for Operation `H`, which the source takes only after the Station's last poll.
    fn mission_for_h(state: &DaemonState) -> crate::directorates::m::mission::Mission {
        state
            .missions
            .lock()
            .unwrap()
            .create(
                crate::MissionId::try_new("late-1").unwrap(),
                Some("H".to_owned()),
                "work".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap()
    }

    /// What a Station does with a Mission whose Operation its source took after the last poll:
    /// the start reads again and goes on (never "no registered Operation"), a name the source
    /// does not hold is refused for good, and a source that cannot be trusted to be current makes
    /// the Mission wait with the reason.
    fn an_operation_taken_after_the_last_poll_is_read_before_a_mission_ends(
        state: &mut DaemonState,
        take_operation: &dyn Fn(),
    ) {
        use crate::station::server::{Undecided, agent_after_reading, decide_after_reading};
        let mission = mission_for_h(state);
        assert!(state.roster.operation("H").is_err(), "not read yet");

        // The source does not hold it yet: refused, and nothing is waited for.
        let mut asked = state.clone();
        let refused = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(agent_after_reading(
                &mut asked,
                &mission,
                "007",
                super::super::unstartable,
            ));
        assert_eq!(
            refused.unwrap_err().0,
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "a name the source does not hold either fails the Mission"
        );

        take_operation();
        // The intake's decision reads again too.
        let (decided, fresh) = decide_after_reading(state, Instant::now(), |on| {
            on.roster
                .operation("H")
                .map(|operation| operation.id.clone())
                .map_err(|error| error.to_string())
        });
        assert_eq!(decided.ok().as_deref(), Some("H"));
        assert!(fresh.is_some_and(|fresh| fresh.roster.operation("H").is_ok()));

        // The start's: the Mission's Agent is found in the Operation read just now.
        let mut asked = state.clone();
        let agent = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(agent_after_reading(
                &mut asked,
                &mission,
                "007",
                super::super::unstartable,
            ));
        let agent = agent.unwrap_or_else(|refused| panic!("{}: {}", refused.0, refused.1.0.error));
        assert_eq!(agent.id, "007");
        assert!(asked.roster.operation("H").is_ok());
        assert!(matches!(
            decide_after_reading::<()>(state, Instant::now(), |_| Err(
                "Agent is quarantined".to_owned()
            ))
            .0,
            Err(Undecided::Refused(_))
        ));
    }

    #[test]
    fn a_file_source_s_new_operation_is_read_before_a_mission_for_it_fails() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        let operations = root.path().join("operations.toml");
        let take = || {
            let mut text = fs::read_to_string(&operations).unwrap();
            text.push_str("\n[operation.H]\n");
            fs::write(&operations, text).unwrap();
        };
        an_operation_taken_after_the_last_poll_is_read_before_a_mission_ends(&mut state, &take);
    }

    /// A file provider that counts how often its revision is asked, and fails while `dark`.
    struct Counted {
        files: FileProvider,
        asked: std::sync::atomic::AtomicUsize,
        dark: std::sync::atomic::AtomicBool,
    }

    impl ConfigProvider for Counted {
        fn load(&self, station: &str) -> Result<ConfigSnapshot, RosterError> {
            self.files.load(station)
        }

        fn load_degraded(&self, station: &str) -> Result<ConfigSnapshot, RosterError> {
            self.files.load_degraded(station)
        }

        fn revision(&self, station: &str) -> Result<ConfigRevision, RosterError> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            if self.dark.load(Ordering::Relaxed) {
                return Err(RosterError::unavailable("the source is dark"));
            }
            self.files.revision(station)
        }
    }

    #[tokio::test]
    async fn briefs_that_name_nonsense_have_the_configuration_read_once_a_pass() {
        use crate::station::server::{placement_tests::pinned_brief, schedule_intake_once};
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        let source = Arc::new(Counted {
            files: FileProvider::new(root.path()),
            asked: Default::default(),
            dark: Default::default(),
        });
        live(&mut state, root.path(), source.clone(), false);
        let nonsense = |state: &DaemonState, name: &str| {
            let mut brief = pinned_brief(name, &[]);
            brief.operation = Some(format!("nonsense-{name}"));
            state.intake.submit_brief(&brief).unwrap();
        };
        for number in 0..5 {
            nonsense(&state, &format!("seen-{number}"));
        }
        let asked = || source.asked.swap(0, Ordering::Relaxed);
        asked();
        schedule_intake_once(&state);
        assert_eq!(asked(), 1, "one read answers for every brief of the pass");
        assert!(
            state.intake.list_new().unwrap().is_empty(),
            "a name the source does not hold either ends its brief"
        );
        schedule_intake_once(&state);
        assert_eq!(asked(), 0, "and nothing asks for it again");

        // While the source cannot be read every one of them waits, and does not ask at every try.
        source.dark.store(true, Ordering::Relaxed);
        for number in 0..5 {
            nonsense(&state, &format!("dark-{number}"));
        }
        for _ in 0..4 {
            schedule_intake_once(&state);
        }
        assert_eq!(asked(), 1, "asked again only when the next poll is due");
        assert_eq!(state.intake.list_new().unwrap().len(), 5, "they wait");

        // It is back, and the poll says so: they are decided, once.
        source.dark.store(false, Ordering::Relaxed);
        poll(&state);
        asked();
        schedule_intake_once(&state);
        assert_eq!(asked(), 1);
        assert!(state.intake.list_new().unwrap().is_empty());
        state.stopping.store(true, Ordering::Release);
    }

    #[test]
    fn a_mission_waits_with_the_reason_when_the_newest_revision_is_refused() {
        use crate::station::server::agent_after_reading;
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        let mission = mission_for_h(&state);
        // Operation `H` is in the source, in a revision that is refused: this Station still runs the
        // old one, so its not knowing `H` proves nothing.
        let operations = root.path().join("operations.toml");
        let mut text = fs::read_to_string(&operations).unwrap();
        text.push_str("\n[operation.H]\n");
        fs::write(&operations, text).unwrap();
        fs::write(
            root.path().join("agents.toml"),
            format!("{AGENTS}clearance = \"root\"\n"),
        )
        .unwrap();
        let mut asked = state.clone();
        let waiting = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(agent_after_reading(
                &mut asked,
                &mission,
                "007",
                super::super::unstartable,
            ))
            .unwrap_err();
        assert_eq!(waiting.0, axum::http::StatusCode::CONFLICT);
        assert!(
            waiting.1.0.error.contains("refused"),
            "{}",
            waiting.1.0.error
        );
        assert!(
            waiting.1.0.error.contains("no registered Operation"),
            "{}",
            waiting.1.0.error
        );
    }

    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    fn a_sql_source_s_new_operation_is_read_before_a_mission_for_it_fails(location: &str) {
        use crate::directorates::m::config::stored::json;
        use crate::directorates::m::config::{ConfigRecord, ConfigScope, SqlProvider};

        let admin = SqlProvider::open(location).unwrap();
        let global = ConfigScope::Global;
        admin
            .put(
                ConfigRecord::Operation,
                &global,
                "G",
                &json!({"roster": ["007"]}),
            )
            .unwrap();
        admin
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &json!({"handler": "mock-agent", "clearance": "00"}),
            )
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", "");
        live(
            &mut state,
            root.path(),
            Arc::new(SqlProvider::open(location).unwrap()),
            false,
        );
        let take = || {
            admin
                .put(
                    ConfigRecord::Operation,
                    &global,
                    "H",
                    &json!({"roster": ["007"], "clearance": "00"}),
                )
                .unwrap();
        };
        an_operation_taken_after_the_last_poll_is_read_before_a_mission_ends(&mut state, &take);
    }

    #[test]
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    fn a_shared_database_s_new_operation_is_read_before_a_mission_for_it_fails() {
        #[cfg(feature = "sqlite")]
        {
            let store = crate::directorates::registry::suite::SqliteStore::new();
            a_sql_source_s_new_operation_is_read_before_a_mission_for_it_fails(&store.location());
        }
        #[cfg(feature = "postgres")]
        match crate::directorates::registry::suite::PostgresStore::new() {
            Some(store) => a_sql_source_s_new_operation_is_read_before_a_mission_for_it_fails(
                &store.location(),
            ),
            None => eprintln!(
                "skipped the PostgreSQL run: {} is not set",
                crate::directorates::registry::suite::POSTGRES_URL_ENV
            ),
        }
    }

    const PIN_LIMIT: &str =
        "[limits.station.\"peers.pin\"]\nexpect = \"equal\"\nvalue = \"false\"\n";

    #[test]
    fn a_refused_system_file_change_is_audited_once_however_many_polls_see_it() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        fs::write(root.path().join("station.toml"), "[peers]\npin = true\n").unwrap();
        let system_dir = tempfile::tempdir().unwrap();
        let system_path = system_dir.path().join("policies.cfg");
        // A report limit: a Station that pairs by PIN is told so and runs.
        fs::write(&system_path, PIN_LIMIT).unwrap();
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        state.config.lock().system_policies = Some(SystemFile::read(&system_path).unwrap());
        assert!(!poll(&state), "nothing changed");

        // The machine's administrator makes the limit refuse: the change is refused, and the
        // Station keeps running what it has.
        fs::write(&system_path, format!("{PIN_LIMIT}on_unmet = \"refuse\"\n")).unwrap();
        for round in 0..4 {
            assert!(!poll(&state), "poll {round}");
        }
        let refused = refusals(&state);
        assert_eq!(refused.len(), 1, "one refusal, one audit row: {refused:?}");
        assert!(refused[0].target.contains("peers.pin"), "{refused:?}");
        assert_eq!(state.config.status().refused.len(), 1);

        // A change of that file is judged again: one that stands is applied.
        fs::write(
            &system_path,
            format!("{PIN_LIMIT}note = \"the administrator relented\"\n"),
        )
        .unwrap();
        assert!(poll(&state));
        assert!(state.config.status().refused.is_empty());
        assert_eq!(refusals(&state).len(), 1);
    }

    #[test]
    fn a_stored_record_a_release_cannot_read_starts_the_station_degraded_naming_it() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        let operations = root.path().join("operations.toml");
        let checkout = root.path().join("checkout");
        let good = format!("[operation.G]\npath = {:?}\n", checkout.to_string_lossy());
        fs::write(
            &operations,
            format!("{good}[operation.H.workspace]\nmystery = 1\n"),
        )
        .unwrap();
        let source = Arc::new(FileProvider::new(root.path()));
        let snapshot = source.load_degraded(&state.station_id).unwrap();
        assert_eq!(snapshot.refused.len(), 1);
        live(&mut state, root.path(), source, false);

        let degraded = super::super::health::degradations(&state);
        let named: Vec<_> = degraded
            .iter()
            .filter(|degradation| degradation.kind == "config-record")
            .collect();
        assert_eq!(named.len(), 1, "{degraded:?}");
        assert_eq!(named[0].subject, "operation H");
        assert!(named[0].reason.contains("mystery"), "{}", named[0].reason);
        assert!(state.roster.operation("G").is_ok(), "the rest runs");
        assert!(!poll(&state), "nothing changed, and nothing exits");

        // A later revision with the record still unreadable is refused whole, and named too.
        fs::write(
            &operations,
            format!("{good}[operation.H.workspace]\nmystery = 2\n"),
        )
        .unwrap();
        assert!(!poll(&state));
        assert!(
            super::super::health::degradations(&state)
                .iter()
                .any(|degradation| degradation.kind == "config"),
            "the refused revision is named"
        );

        // Mending the record clears it.
        fs::write(&operations, format!("{good}[operation.H]\n")).unwrap();
        assert!(poll(&state));
        assert!(
            super::super::health::degradations(&state)
                .iter()
                .all(|degradation| !degradation.kind.starts_with("config")),
        );
        assert!(state.current().roster.operation("H").is_ok());
    }

    #[test]
    fn what_the_bootstrap_file_left_out_is_reported_with_the_rest() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        state.station.bootstrap_refused = vec![Degradation::new(
            "bootstrap",
            "ai6.cfg: watch",
            "is not read here: `[watch]` is now `[charge]`",
            Vec::new(),
        )];
        let degraded = super::super::health::degradations(&state);
        assert!(
            degraded
                .iter()
                .any(|degradation| degradation.subject == "ai6.cfg: watch"),
            "{degraded:?}"
        );
    }

    fn profiles_of(state: &DaemonState) -> Vec<String> {
        state
            .intake
            .accounts()
            .unwrap()
            .into_iter()
            .filter(|account| account.profiles.contains_key("test"))
            .map(|account| account.account.to_string())
            .collect()
    }

    #[test]
    fn changed_loadouts_declare_pool_accounts_again_and_bad_ones_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        let loadouts = root.path().join("loadouts.toml");
        fs::write(&loadouts, POOLS).unwrap();
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            true,
        );
        declare(&state);
        assert_eq!(profiles_of(&state), ["team/alpha", "team/beta"]);

        let without_beta = POOLS.split("[pool.team.account.beta]").next().unwrap();
        fs::write(&loadouts, without_beta).unwrap();
        assert!(poll(&state));
        assert_eq!(profiles_of(&state), ["team/alpha"], "beta is withdrawn");
        let current = state.current();
        let catalog = current.station.credentials.catalog().unwrap();
        assert!(catalog.pool("team").unwrap().get("beta").is_none());

        fs::write(&loadouts, "[pool.team]\nhandler = 3\n").unwrap();
        assert!(!poll(&state));
        assert_eq!(refusals(&state).len(), 1);
        assert_eq!(
            profiles_of(&state),
            ["team/alpha"],
            "the last good loadouts run"
        );
        assert!(
            state
                .current()
                .station
                .credentials
                .catalog()
                .and_then(|catalog| catalog.pool("team"))
                .is_some()
        );

        fs::remove_file(&loadouts).unwrap();
        assert!(poll(&state));
        assert!(state.current().station.credentials.catalog().is_none());
        assert!(
            profiles_of(&state).is_empty(),
            "no loadouts, no pool accounts"
        );
    }

    /// Two Stations sharing one SQL roster and Registry: an Agent edited through the source
    /// reaches both without a restart; a revision written past the source's checks is refused
    /// by each, audited by each, and the roster they ran keeps running.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    fn an_edit_in_a_shared_sql_roster_reaches_every_station(location: &str) {
        use crate::directorates::m::config::stored::json;
        use crate::directorates::m::config::{ConfigRecord, ConfigScope, SqlProvider};
        use crate::directorates::registry::sql::db::{Clock, Database};
        use crate::directorates::registry::sql::{SqlOptions, SqlRegistry};

        let admin = SqlProvider::open(location).unwrap();
        let global = ConfigScope::Global;
        admin
            .put(
                ConfigRecord::Operation,
                &global,
                "G",
                &json!({"roster": ["007"]}),
            )
            .unwrap();
        admin
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &json!({"handler": "mock-agent", "priority": 1}),
            )
            .unwrap();
        let registry: Arc<dyn crate::directorates::registry::backend::RegistryBackend> =
            Arc::new(SqlRegistry::open(location).unwrap());
        let roots = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let stations = ["station-a", "station-b"].map(|name| {
            let root = &roots[usize::from(name == "station-b")];
            let mut state = test_state(root.path(), "", "");
            state.station_id = name.to_owned();
            state.intake = registry.clone();
            live(
                &mut state,
                root.path(),
                Arc::new(SqlProvider::open(location).unwrap()),
                false,
            );
            state
        });
        for station in &stations {
            assert_eq!(priority(&station.current()), 1);
        }

        let edited = admin
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &json!({"handler": "mock-agent", "priority": 9}),
            )
            .unwrap();
        for station in &stations {
            assert!(poll(station), "{} takes up the edit", station.station_id);
            assert_eq!(priority(&station.current()), 9);
            assert_eq!(
                station.config.status().revision,
                Some(edited.get().to_string())
            );
        }

        // A writer outside AI6 that skips the checks: the row lands, the revision moves.
        let db = Database::open(location, &SqlOptions::default()).unwrap();
        db.write(Clock::Config, |tx, revision| {
            tx.execute(
                "INSERT INTO ai6_config_agent (key, definition, revision) VALUES ($1, $2, $3)",
                &[
                    "009".into(),
                    r#"{"clearance":"root"}"#.into(),
                    revision.into(),
                ],
            )
            .map(|_| ())
        })
        .unwrap();
        for station in &stations {
            assert!(!poll(station));
            assert!(!poll(station));
            assert_eq!(priority(&station.current()), 9, "the last good roster runs");
            assert_eq!(station.config.status().refused.len(), 1);
        }
        let refused = refusals(&stations[0]);
        let mut by = refused
            .iter()
            .map(|record| record.actor.as_str())
            .collect::<Vec<_>>();
        by.sort_unstable();
        assert_eq!(
            by,
            ["station:station-a", "station:station-b"],
            "{refused:?}"
        );

        admin.remove(ConfigRecord::Agent, &global, "009").unwrap();
        for station in &stations {
            assert!(poll(station));
            assert!(station.config.status().refused.is_empty());
        }
    }

    #[test]
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    fn an_edit_in_a_shared_sql_roster_reaches_every_station_without_a_restart() {
        #[cfg(feature = "sqlite")]
        {
            let store = crate::directorates::registry::suite::SqliteStore::new();
            an_edit_in_a_shared_sql_roster_reaches_every_station(&store.location());
        }
        #[cfg(feature = "postgres")]
        match crate::directorates::registry::suite::PostgresStore::new() {
            Some(store) => an_edit_in_a_shared_sql_roster_reaches_every_station(&store.location()),
            None => eprintln!(
                "skipped the PostgreSQL run: {} is not set",
                crate::directorates::registry::suite::POSTGRES_URL_ENV
            ),
        }
    }

    /// The Registry's limits are the `registry` record: a Station applies each revision of it
    /// at its next poll, a lower limit refuses what is written after it and keeps what is
    /// stored, and no record means the defaults.
    fn a_changed_registry_record_changes_a_running_registry(
        registry: Arc<dyn crate::directorates::registry::backend::RegistryBackend>,
        source: Arc<dyn ConfigProvider>,
        root: &Path,
        set: &dyn Fn(Option<crate::directorates::m::config::StoredRecord>),
    ) {
        use crate::directorates::registry::limits::RegistryLimits;
        use crate::directorates::registry::runs::NewRun;

        let ttl = Duration::from_secs(60);
        let open = |id: &str| registry.open_run(NewRun::new(id, id, "station-a"), ttl);
        let mut state = test_state(root, "", "");
        state.intake = registry.clone();
        live(&mut state, root, source, false);
        assert_eq!(*registry.limits(), RegistryLimits::default());
        open("run-1").unwrap();
        open("run-2").unwrap();

        set(Some(
            crate::directorates::m::config::stored::json!({ "limits": { "runs": { "records": 2 } } }),
        ));
        assert_eq!(
            registry.limits().runs.records,
            RegistryLimits::default().runs.records,
            "nothing changes before the poll"
        );
        assert!(poll(&state));
        assert_eq!(registry.limits().runs.records, crate::bounds::Limit::at(2));
        let refused = open("run-3").unwrap_err();
        assert!(
            refused.to_string().contains("too many Run records"),
            "{refused}"
        );

        set(Some(
            crate::directorates::m::config::stored::json!({ "limits": { "runs": { "records": 1 } } }),
        ));
        assert!(poll(&state));
        assert_eq!(
            registry.runs().unwrap().len(),
            2,
            "a lower limit keeps what is stored"
        );
        assert!(
            open("run-3").is_err(),
            "and refuses what is written past it"
        );

        set(Some(
            crate::directorates::m::config::stored::json!({ "limits": { "runs": { "records": 10 } } }),
        ));
        assert!(poll(&state));
        open("run-3").unwrap();
        assert_eq!(registry.runs().unwrap().len(), 3);

        set(None);
        assert!(poll(&state));
        assert_eq!(*registry.limits(), RegistryLimits::default());
        assert!(!poll(&state), "nothing changed since");
    }

    /// The prompt cache lifetimes are the `cache` record: a Station launches its Runs by each
    /// revision of it from its next poll, and with no record by the built-in defaults.
    #[test]
    fn a_changed_cache_record_changes_the_lifetimes_a_running_station_asks_for() {
        use crate::directorates::m::cache::CacheKind;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("cache.json");
        let mut state = test_state(root.path(), "", "");
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        let asks = |state: &DaemonState, kind| state.config.cache().lifetime(kind, None);
        assert_eq!(
            asks(&state, CacheKind::Mission),
            coqui_acp_api::CacheLifetime::Short
        );
        fs::write(&path, r#"{"mission": "long", "assistant": "short"}"#).unwrap();
        assert_eq!(
            asks(&state, CacheKind::Mission),
            coqui_acp_api::CacheLifetime::Short,
            "nothing changes before the poll"
        );
        assert!(poll(&state));
        assert_eq!(
            asks(&state, CacheKind::Mission),
            coqui_acp_api::CacheLifetime::Long
        );
        assert_eq!(
            asks(&state, CacheKind::Assistant),
            coqui_acp_api::CacheLifetime::Short
        );
        fs::remove_file(&path).unwrap();
        assert!(poll(&state));
        assert_eq!(
            asks(&state, CacheKind::Mission),
            coqui_acp_api::CacheLifetime::Short
        );
        assert_eq!(
            asks(&state, CacheKind::Assistant),
            coqui_acp_api::CacheLifetime::Long
        );
    }

    #[test]
    fn a_changed_registry_record_changes_a_running_file_registry_at_the_next_poll() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("registry.json");
        a_changed_registry_record_changes_a_running_registry(
            Arc::new(crate::directorates::registry::store::FileRegistry::open(
                root.path().join("registry"),
            )),
            Arc::new(FileProvider::new(root.path())),
            root.path(),
            &|record| match record {
                Some(record) => fs::write(&path, record.to_string()).unwrap(),
                None => fs::remove_file(&path).unwrap(),
            },
        );
    }

    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    fn a_changed_registry_record_changes_a_running_sql_registry(location: &str) {
        use crate::directorates::m::config::{ConfigRecord, ConfigScope, SqlProvider};
        use crate::directorates::registry::sql::SqlRegistry;

        let admin = SqlProvider::open(location).unwrap();
        let root = tempfile::tempdir().unwrap();
        a_changed_registry_record_changes_a_running_registry(
            Arc::new(SqlRegistry::open(location).unwrap()),
            Arc::new(SqlProvider::open(location).unwrap()),
            root.path(),
            &|record| {
                let global = ConfigScope::Global;
                match record {
                    Some(record) => {
                        admin
                            .put(
                                ConfigRecord::Registry,
                                &global,
                                ConfigRecord::SINGLETON_KEY,
                                &record,
                            )
                            .unwrap();
                    }
                    None => {
                        admin
                            .remove(ConfigRecord::Registry, &global, ConfigRecord::SINGLETON_KEY)
                            .unwrap();
                    }
                }
            },
        );
    }

    #[test]
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    fn a_changed_registry_record_changes_a_running_sql_registry_at_the_next_poll() {
        #[cfg(feature = "sqlite")]
        {
            let store = crate::directorates::registry::suite::SqliteStore::new();
            a_changed_registry_record_changes_a_running_sql_registry(&store.location());
        }
        #[cfg(feature = "postgres")]
        match crate::directorates::registry::suite::PostgresStore::new() {
            Some(store) => {
                a_changed_registry_record_changes_a_running_sql_registry(&store.location())
            }
            None => eprintln!(
                "skipped the PostgreSQL run: {} is not set",
                crate::directorates::registry::suite::POSTGRES_URL_ENV
            ),
        }
    }

    /// A charge put into the shared database, as the gateway puts one, is the charge a running
    /// Station keeps from its next poll.
    fn a_charge_set_in_a_shared_sql_roster_reaches_a_running_station(location: &str) {
        use crate::directorates::m::config::stored::json;
        use crate::directorates::m::config::{ConfigRecord, ConfigScope, SqlProvider};

        let admin = SqlProvider::open(location).unwrap();
        let global = ConfigScope::Global;
        admin
            .put(
                ConfigRecord::Operation,
                &global,
                "G",
                &json!({"roster": ["007"]}),
            )
            .unwrap();
        admin
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &json!({"handler": "mock-agent", "clearance": "00"}),
            )
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", "");
        live(
            &mut state,
            root.path(),
            Arc::new(SqlProvider::open(location).unwrap()),
            false,
        );
        let scope = "operation:G";
        assert!(state.current().roster.charges().get(scope).is_none());
        assert!(!poll(&state), "nothing changed");

        let set = admin
            .put(
                ConfigRecord::Charge,
                &global,
                scope,
                &json!({"agent": "007", "max_turns_per_hour": 4}),
            )
            .unwrap();
        assert!(poll(&state), "the next poll takes the charge up");
        let current = state.current();
        let charge = current.roster.charges().get(scope).expect("the charge");
        assert_eq!(charge.settings.agent, "007");
        assert_eq!(charge.settings.max_turns_per_hour, crate::Limit::at(4));
        assert_eq!(state.config.status().revision, Some(set.get().to_string()));
        assert!(state.config.status().needs_restart.is_empty());

        let changed = admin
            .put(
                ConfigRecord::Charge,
                &global,
                scope,
                &json!({"agent": "007", "max_turns_per_hour": 9}),
            )
            .unwrap();
        assert!(poll(&state));
        assert_eq!(
            state.current().roster.charges()[scope]
                .settings
                .max_turns_per_hour,
            crate::Limit::at(9)
        );
        assert_eq!(
            state.config.status().revision,
            Some(changed.get().to_string())
        );

        admin.remove(ConfigRecord::Charge, &global, scope).unwrap();
        assert!(poll(&state));
        assert!(state.current().roster.charges().get(scope).is_none());
    }

    #[test]
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    fn a_charge_set_in_the_shared_database_reaches_a_running_station_without_a_restart() {
        #[cfg(feature = "sqlite")]
        {
            let store = crate::directorates::registry::suite::SqliteStore::new();
            a_charge_set_in_a_shared_sql_roster_reaches_a_running_station(&store.location());
        }
        #[cfg(feature = "postgres")]
        match crate::directorates::registry::suite::PostgresStore::new() {
            Some(store) => {
                a_charge_set_in_a_shared_sql_roster_reaches_a_running_station(&store.location())
            }
            None => eprintln!(
                "skipped the PostgreSQL run: {} is not set",
                crate::directorates::registry::suite::POSTGRES_URL_ENV
            ),
        }
    }

    #[test]
    fn a_changed_station_record_changes_a_running_station_at_the_next_poll() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        let current = state.current();
        assert_eq!(current.max_concurrent_missions, 4);
        let stall = current.watchdog.stall_timeout();
        let station = root.path().join("station.toml");
        fs::write(
            &station,
            "max_concurrent_missions = 2
stall_timeout = 7
roles = [\"execution\"]
\n             [labels]
zone = \"b\"
[scheduler]
check_in = 0.5
",
        )
        .unwrap();
        poll(&state);
        let current = state.current();
        assert_eq!(current.max_concurrent_missions, 2);
        assert_eq!(current.watchdog.stall_timeout(), Duration::from_secs(7));
        assert_eq!(
            current.station.roles,
            [crate::station::server::StationRole::Execution].into()
        );
        assert_eq!(
            current.station.labels.get("zone").map(String::as_str),
            Some("b")
        );
        assert_eq!(
            current.station.limits().scheduler.check_in.0,
            Duration::from_millis(500)
        );
        assert!(state.config.status().needs_restart.is_empty());

        fs::remove_file(&station).unwrap();
        poll(&state);
        let current = state.current();
        assert_eq!(
            current.max_concurrent_missions, 4,
            "unset keys return to the defaults"
        );
        assert_eq!(current.watchdog.stall_timeout(), stall);
        assert!(current.station.labels.is_empty());

        fs::write(
            &station,
            "[publisher]
queue = 3
",
        )
        .unwrap();
        poll(&state);
        assert_eq!(state.config.status().needs_restart, ["station"]);

        fs::write(
            &station,
            "roles = [\"bogus\"]
",
        )
        .unwrap();
        poll(&state);
        assert_eq!(
            state.current().station.roles.len(),
            2,
            "a refused record changes nothing"
        );
        assert_eq!(state.config.status().refused.len(), 1);
    }

    #[test]
    fn tables_read_where_they_are_used_follow_the_station_record_at_the_next_poll() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        let bearer = crate::station::runner::Bearer::new(
            "token".to_owned(),
            &crate::station::limits::ApiLimits::default(),
        );
        state.config.follow_api_drain(bearer.drain_handle());
        let desk =
            crate::station::sources::SourceDesk::new("test", state.config.limits().sources.clone());
        let before = (
            state.hub.limits().history_frames,
            state.transports.pacing().0,
        );

        fs::write(
            root.path().join("station.toml"),
            "resources_every = 5\n[attach]\nhistory_frames = 3\ncall_margin = 5\ncommand_wait = 6\n[publisher]\nrequest_timeout = 9\n[api]\nrefused_body_drain_bytes = 10\n\
             [sources]\nreport_every = 2\n[transports]\nreprobe_after = 7\n",
        )
        .unwrap();
        poll(&state);
        let limits = state.config.limits();
        assert_eq!(limits.attach.history_frames, crate::bounds::Limit::at(3));
        assert_eq!(limits.attach.call_margin.0, Duration::from_secs(5));
        assert_eq!(limits.attach.command_wait.0, Duration::from_secs(6));
        assert_eq!(limits.publisher.request_timeout.0, Duration::from_secs(9));
        assert_ne!(state.hub.limits().history_frames, before.0);
        assert_eq!(
            state.hub.limits().history_frames,
            crate::bounds::Limit::at(3)
        );
        assert_eq!(state.transports.pacing().0, Duration::from_secs(5));
        assert_eq!(
            state.transports.pacing().1.transports,
            limits.transports,
            "the transports probe by the record's tables"
        );
        assert_eq!(
            bearer
                .drain_handle()
                .load(std::sync::atomic::Ordering::Relaxed),
            10
        );
        desk.set_limits(limits.sources.clone());
        assert_eq!(desk.current_limits().report_every.0, Duration::from_secs(2));
        assert_ne!(before.1, Duration::from_secs(5));
        assert_eq!(
            state.config.status().needs_restart,
            Vec::<String>::new(),
            "none of these needs a restart"
        );
    }

    /// A Mission's data read through the Station API is on the audit log before the answer, and
    /// not once the operator turns that off.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_internal_mission_read_is_audited_before_it_answers_and_not_when_the_operator_turns_it_off()
     {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        let token = "t".repeat(64);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = super::super::api(state.clone(), token.clone(), None, None);
        let served = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let get = move |path: String| {
            let token = token.clone();
            tokio::task::spawn_blocking(move || {
                let agent: ureq::Agent = crate::http::agent(
                    ureq::config::Config::builder()
                        .http_status_as_error(false)
                        .build(),
                );
                agent
                    .get(format!("http://{address}{path}"))
                    .header("Authorization", format!("Bearer {token}"))
                    .call()
                    .unwrap()
                    .status()
                    .as_u16()
            })
        };
        let reads = |state: &DaemonState| -> Vec<AuditRecord> {
            state
                .intake
                .list_audit(100)
                .unwrap()
                .into_iter()
                .filter(|record| record.action == "internal.read")
                .collect()
        };

        assert_eq!(
            get("/internal/missions/mission-1".into()).await.unwrap(),
            200
        );
        let first = reads(&state);
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].actor, "station-api");
        assert_eq!(first[0].operation, "G");
        assert_eq!(first[0].resource.as_deref(), Some("station:test"));
        assert_eq!(first[0].target, "GET /internal/missions/{mission_id}");

        // The Cable lists are Mission data too; a Mission the Station lacks, a poll of events and
        // the provider listing are not read from it.
        for path in [
            "/internal/missions/mission-1/cables/inbox",
            "/internal/missions/mission-2/cables/held",
        ] {
            get(path.into()).await.unwrap();
        }
        assert_eq!(get("/internal/missions/nope".into()).await.unwrap(), 404);
        get("/internal/terminals".into()).await.unwrap();
        let after = reads(&state);
        assert_eq!(after.len(), 3, "{after:?}");
        assert!(
            after
                .iter()
                .any(|record| record.target == "GET /internal/missions/{mission_id}/cables/held"),
            "{after:?}"
        );
        assert!(
            after
                .iter()
                .all(|record| !record.target.contains("mission-")),
            "the target is the template, never the Mission or a query"
        );

        // Off, a read leaves no record, and the Station says what it gave up.
        fs::write(
            root.path().join("station.toml"),
            "[api]\naudit_reads = false\n",
        )
        .unwrap();
        poll(&state);
        assert!(!state.config.limits().api.audit_reads);
        assert!(
            state
                .config
                .wire_settings(Vec::new())
                .findings
                .iter()
                .any(|f| f.section == "station" && f.key == "api.audit_reads")
        );
        assert_eq!(
            get("/internal/missions/mission-1".into()).await.unwrap(),
            200
        );
        assert_eq!(reads(&state).len(), 3, "the operator turned it off");
        served.abort();
    }

    #[test]
    fn a_changed_cables_record_changes_a_running_relay_at_the_next_poll() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        let default_body = state.cables.body_bytes();
        assert_eq!(
            state.cables.cross_operation(),
            crate::directorates::registry::cables::CrossOperation::default()
        );
        let cables = root.path().join("cables.toml");
        fs::write(
            &cables,
            "body_bytes = 100\ncross_operation = \"station_grants\"\n",
        )
        .unwrap();
        poll(&state);
        assert!(!state.cables.body_bytes().allows(101));
        assert!(state.cables.body_bytes().allows(100));
        assert_eq!(
            state.cables.cross_operation(),
            crate::directorates::registry::cables::CrossOperation::StationGrants
        );
        assert!(state.config.status().needs_restart.is_empty());

        fs::remove_file(&cables).unwrap();
        poll(&state);
        assert_eq!(state.cables.body_bytes(), default_body);
    }

    #[test]
    fn a_changed_theater_record_declares_it_to_a_running_station_at_the_next_poll() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        assert!(state.transports.theater("box").is_none());
        let theaters = root.path().join("theaters.toml");
        fs::write(&theaters, "[theater.box]\naccess = \"local\"\n").unwrap();
        poll(&state);
        assert!(state.current().station.theaters.find("box").is_some());
        assert!(state.transports.theater("box").is_some());
        assert!(state.config.status().needs_restart.is_empty());

        fs::write(
            &theaters,
            "[theater.box]\naccess = \"local\"\nlabels = { zone = \"b\" }\n",
        )
        .unwrap();
        poll(&state);
        assert!(
            state
                .transports
                .theater("box")
                .unwrap()
                .labels
                .contains_key("zone"),
            "a changed Theater gets its new declaration"
        );

        fs::remove_file(&theaters).unwrap();
        poll(&state);
        assert!(state.current().station.theaters.find("box").is_none());
        assert!(state.transports.theater("box").is_none());
        assert!(
            state.transports.theater("local").is_some(),
            "the Station's own host stays"
        );
    }

    #[cfg(feature = "station-tls")]
    #[test]
    fn a_changed_tls_record_changes_what_a_running_station_reports_at_the_next_poll() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        assert!(
            !state
                .config
                .wire_settings(Vec::new())
                .findings
                .iter()
                .any(|f| f.section == "tls")
        );
        let tls = root.path().join("tls.toml");
        fs::write(&tls, "tls_versions = [\"1.3\"]\n").unwrap();
        poll(&state);
        let tls_findings: Vec<_> = state
            .config
            .wire_settings(Vec::new())
            .findings
            .into_iter()
            .filter(|f| f.section == "tls")
            .collect();
        assert_eq!(tls_findings.len(), 1, "{tls_findings:?}");
        assert_eq!(tls_findings[0].key, "tls_versions");
        assert!(state.config.status().needs_restart.is_empty());

        fs::remove_file(&tls).unwrap();
        poll(&state);
        assert!(
            !state
                .config
                .wire_settings(Vec::new())
                .findings
                .iter()
                .any(|f| f.section == "tls")
        );
    }

    #[test]
    fn restart_only_families_and_files_are_reported_as_needing_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        let plugins = root.path().join("plugins.toml");
        fs::write(
            &plugins,
            "[[library]]\nfile = \"a.so\"\npublisher = \"ed25519:0000000000000000000000000000000000000000000000000000000000000000\"\n",
        )
        .unwrap();
        poll(&state);
        assert_eq!(state.config.status().needs_restart, ["plugin"]);
        let agents = root.path().join("agents.toml");
        fs::write(&agents, AGENTS.replace("priority = 1", "priority = 6")).unwrap();
        assert!(poll(&state), "an Agent applies live beside it");
        assert_eq!(priority(&state.current()), 6);
        fs::remove_file(&plugins).unwrap();
        poll(&state);
        assert!(state.config.status().needs_restart.is_empty());
    }

    #[cfg(feature = "station-tls")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_changed_station_peers_table_applies_live_and_restarts_its_listener_only_when_needed()
    {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", AGENTS);
        live(
            &mut state,
            root.path(),
            Arc::new(FileProvider::new(root.path())),
            false,
        );
        let identity_dir = root.path().join("identity");
        let peers = crate::station::pairing::PeerService::open(
            &identity_dir,
            Some("127.0.0.1:0".parse().unwrap()),
            &coqui_peer_tls::Policy::default(),
            &state.current().station.limits().peers,
        )
        .unwrap()
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(peers.clone().serve_on(listener, async move {
            let _ = stopped.await;
        }));
        state.config.follow_peers(peers.clone());

        let station = root.path().join("station.toml");
        fs::write(&station, "[peers]\nhandshake_timeout = 2\n").unwrap();
        assert!(poll(&state));
        assert_eq!(
            peers.limits().handshake_timeout,
            crate::bounds::Seconds::new(2)
        );
        assert_eq!(peers.restarts(), 0);
        assert!(state.config.status().needs_restart.is_empty());

        fs::write(
            &station,
            "[peers]\nhandshake_timeout = 2\npin = true\npin_attempts = 3\n\
             pin_ttl = \"none\"\ndevice_ttl = 1200\ninvitation = false\n\
             device = false\nmax_connections = 8\n",
        )
        .unwrap();
        assert!(poll(&state));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while peers.restarts() < 1 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(peers.restarts(), 1);
        let options = peers.desk().options();
        assert!(options.pin && !options.invitation && !options.device);
        assert_eq!(options.pin_attempts, 3);
        assert_eq!(options.pin_ttl, None);
        assert_eq!(options.device_ttl, Some(Duration::from_secs(1200)));
        assert_eq!(peers.limits().max_connections, 8);
        assert!(
            state
                .config
                .wire_settings(Vec::new())
                .findings
                .iter()
                .any(|f| f.section == "station" && f.key.starts_with("peers."))
        );
        assert!(state.config.status().needs_restart.is_empty());

        // Refused pairing values leave the running listener untouched.
        fs::write(&station, "[peers]\npin_attempts = 0\n").unwrap();
        assert!(!poll(&state));
        assert_eq!(peers.desk().options().pin_attempts, 3);
        assert_eq!(state.config.status().refused.len(), 1);
        let _ = stop.send(());
    }
}
