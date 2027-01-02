//! The Station's configuration values and the `serve` options.

use super::*;

/// The loopback address used by the daemon's private health endpoint.
pub const DEFAULT_LISTEN: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 7081);

/// Default number of Agent Runs this daemon may start concurrently.
pub const DEFAULT_MAX_CONCURRENT_MISSIONS: usize = 4;

/// How often a Station samples the resources of each Theater other than its own host, unless
/// [`StationConfigBuilder::resources_every`] says otherwise. The full requirements probe, which
/// samples them too, runs every 300 seconds.
pub const DEFAULT_RESOURCES_EVERY: Duration = Duration::from_secs(60);

/// How often a Windows Station samples its own host's processor queue for the load it
/// reports, unless [`StationConfigBuilder::load_sample_every`] says otherwise. Hosts that keep
/// a load average of their own ignore it.
pub const DEFAULT_LOAD_SAMPLE_EVERY: Duration = Duration::from_secs(5);

/// How often a Station asks its configuration source whether the roster or `loadouts.toml`
/// changed, unless [`StationConfigBuilder::config_poll`] says otherwise.
pub const DEFAULT_CONFIG_POLL: Duration = Duration::from_secs(5);

/// A capability advertised by an AI6 execution Station.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StationRole {
    /// May be elected Headquarters and assign incoming briefs.
    Control,
    /// May run Missions leased to this Station.
    Execution,
}

impl StationRole {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Execution => "execution",
        }
    }
}

/// The bootstrap file a Station started from. Two are the same when they are one reading of it.
#[derive(Debug, Clone)]
pub(super) struct StartedFrom(
    pub(super) Arc<crate::bootstrap::Located<crate::bootstrap::Bootstrap>>,
);

impl PartialEq for StartedFrom {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for StartedFrom {}

impl std::ops::Deref for StartedFrom {
    type Target = crate::bootstrap::Located<crate::bootstrap::Bootstrap>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Role and placement labels advertised by one daemon Station.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationConfig {
    pub(super) roles: BTreeSet<StationRole>,
    pub(super) labels: BTreeMap<String, String>,
    pub(super) terminal: Option<String>,
    /// Where Moneypenny's harness reaches her tools; none is the address published to.
    pub(super) assistant_tools_url: Option<String>,
    /// Theaters declared in code; `serve` merges them over `theaters.toml` into `theaters`.
    pub(super) extra_theaters: Vec<Theater>,
    pub(super) theaters: Theaters,
    /// Q's loadouts and secret backend, and the credential leases issued to Runs.
    pub(super) credentials: credentials::CredentialDesk,
    pub(super) headquarters_lease: Duration,
    pub(super) resources_every: Duration,
    pub(super) load_sample_every: Duration,
    pub(super) config_poll: Duration,
    pub(super) hygiene: crate::station::safehouse::SafeHouseHygiene,
    /// Where the Station keeps its state; `None` is the platform's state directory.
    pub(super) state_dir: Option<PathBuf>,
    /// Where its sealing key is kept, beside its identity; `None` is the state directory.
    pub(super) sealing_dir: Option<PathBuf>,
    /// What a relative `path` in an `[overlay.<name>]` is read against.
    pub(super) overlay_base: Option<PathBuf>,
    /// What overlays' deliveries keep between Runs.
    pub(super) overlay_keeper: Arc<crate::station::overlays::Keeper>,
    /// The private files the Station could not make owner-only at start, reported at check-in.
    pub(super) key_file_notices: Vec<crate::station::settings_status::SettingsNotice>,
    /// How this Station hosts its Bohío node when it serves it itself, reported at check-in; none
    /// when a service of its own does or nothing does.
    pub(super) node_hosting: Option<&'static str>,
    /// The node this process serves, through which a node that only dials is reached.
    pub(super) node_links: crate::station::node::theater::NodeLinks,
    /// Where a Bohío socket that arrives on the API port goes: this process's node, or nowhere.
    pub(super) node_handoff: crate::station::node::shared_port::Handoff,
    /// What the bootstrap file holds that this release does not declare, and left out.
    pub(super) bootstrap_refused: Vec<Degradation>,
    /// The bootstrap file the program was started with, from which M writes that of a Station it adds.
    #[cfg_attr(not(feature = "cables-mcp"), allow(dead_code))]
    pub(super) bootstrap: Option<StartedFrom>,
    /// The Station's own directories an assistant's interpreters may never read.
    pub(super) protected_paths: Vec<PathBuf>,
    /// The pins and profile a runner the Station starts on its own host checks against.
    pub(super) runner_pins: Option<(crate::PinSet, crate::PluginProfile)>,
    /// The `station` record's tables: what bounds and paces the Station's work.
    pub(super) limits: Arc<StationLimits>,
    /// Whether this Station clones missing Operation checkouts in the background (`[ops] clone_missing`).
    pub(super) clone_missing_checkouts: bool,
    /// How long one such clone may take (`[ops] clone_timeout`).
    pub(super) checkout_clone_timeout: Duration,
    /// What this Station's node lends to the other Stations, and where it keeps their repositories.
    pub(super) shares: crate::station::share::Shares,
    /// The `ai6` Git starts to reach another Station's node; the running program when none.
    pub(super) share_program: Option<PathBuf>,
    /// What a Run's secret tools are set to: the crate's defaults unless a test says otherwise.
    #[cfg(feature = "cables-mcp")]
    pub(super) secret_settings: Arc<coqui_acp_secrets::Settings>,
}

impl StationConfig {
    #[cfg_attr(not(feature = "publisher"), allow(dead_code))]
    pub(crate) fn protected_paths(&self) -> &[PathBuf] {
        &self.protected_paths
    }

    /// The `station` record's tables the Station runs by.
    pub(crate) fn limits(&self) -> &StationLimits {
        &self.limits
    }

    /// What a Run's secret tools are set to.
    #[cfg(feature = "cables-mcp")]
    pub(crate) fn secret_settings(&self) -> &coqui_acp_secrets::Settings {
        &self.secret_settings
    }

    /// The state directory: the one set with [`StationConfig::state_dir`], else the
    /// platform's.
    pub(crate) fn state_dir(&self) -> io::Result<PathBuf> {
        match &self.state_dir {
            Some(dir) => Ok(dir.clone()),
            None => crate::bootstrap::platform_state_dir().map_err(io::Error::from),
        }
    }
}

/// Builds a [`StationConfig`]: set what differs from the defaults, then [`build`](Self::build).
#[derive(Debug, Clone)]
#[must_use]
pub struct StationConfigBuilder(StationConfig);

impl StationConfig {
    /// A builder over the default [`StationConfig`].
    pub fn builder() -> StationConfigBuilder {
        StationConfigBuilder(Self::default())
    }

    /// A builder over this value, to change what it holds.
    pub fn into_builder(self) -> StationConfigBuilder {
        StationConfigBuilder(self)
    }
}

impl StationConfigBuilder {
    /// The finished [`StationConfig`].
    #[must_use]
    pub fn build(self) -> StationConfig {
        self.0
    }

    /// Runs by `limits` in place of the `station` record's tables.
    #[cfg(test)]
    pub(crate) fn limits(mut self, limits: StationLimits) -> Self {
        self.0.limits = Arc::new(limits);
        self
    }

    /// Opens a Run's secret tools by `settings` in place of the crate's defaults.
    #[cfg(all(test, feature = "cables-mcp"))]
    pub(crate) fn secret_settings(mut self, settings: coqui_acp_secrets::Settings) -> Self {
        self.0.secret_settings = Arc::new(settings);
        self
    }
}

impl StationConfigBuilder {
    /// Keeps the Station's state (its ID, Mission book, safe houses, account homes and
    /// verified provider libraries) in `dir` instead of the platform's state directory
    /// ([`platform_state_dir`](crate::bootstrap::platform_state_dir)).
    pub fn state_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.0.state_dir = Some(dir.into());
        self
    }

    /// Reports at check-in that this Station serves its Bohío node itself, in its own process
    /// (`station::node::HOSTING_IN_PROCESS`); `None` reports nothing.
    pub fn node_hosting(mut self, hosting: Option<&'static str>) -> Self {
        self.0.node_hosting = hosting;
        self
    }

    /// The node this process serves, held where a Theater that is another Station's host finds it: a
    /// node that only dials is reached over the link it holds.
    pub fn node_links(mut self, links: crate::station::node::theater::NodeLinks) -> Self {
        self.0.node_links = links;
        self
    }

    /// What this Station's node lends to the other Stations: the same value the node answers by.
    pub fn shares(mut self, shares: crate::station::share::Shares) -> Self {
        self.0.shares = shares;
        self
    }

    /// Hands a Bohío socket that arrives on the API port to `handoff` (the node this process serves)
    /// instead of closing it.
    pub fn node_handoff(mut self, handoff: crate::station::node::shared_port::Handoff) -> Self {
        self.0.node_handoff = handoff;
        self
    }

    /// Reports `notices`, the private files the Station could not make owner-only at start
    /// (`station::private_files::Kept`), at check-in.
    pub fn key_file_notices(
        mut self,
        notices: Vec<crate::station::settings_status::SettingsNotice>,
    ) -> Self {
        self.0.key_file_notices = notices;
        self
    }

    /// Reports `refused`, the tables and fields of the bootstrap file this release does not
    /// declare and left out ([`Located::refused`](crate::bootstrap::Located::refused)), at every
    /// check-in under `degraded`.
    pub fn bootstrap_refusals(mut self, refused: Vec<Degradation>) -> Self {
        self.0.bootstrap_refused = refused;
        self
    }

    /// Remembers the bootstrap file the program was started with, with the command line over it:
    /// what M writes into the bootstrap file of a Station it adds comes from there.
    pub fn bootstrap(
        mut self,
        located: crate::bootstrap::Located<crate::bootstrap::Bootstrap>,
    ) -> Self {
        self.0.bootstrap = Some(StartedFrom(Arc::new(located)));
        self
    }

    /// Adds a directory of the Station's own, such as its identity directory, that an
    /// assistant's interpreters may never read. Its state and secrets directories are always
    /// among them.
    pub fn protected_path(mut self, dir: impl Into<PathBuf>) -> Self {
        self.0.protected_paths.push(dir.into());
        self
    }

    /// Sets which directories in a kept safe house are rebuildable caches and how long a
    /// terminal Mission's safe house is left alone before the Station's charge may remove them
    /// (default [`SafeHouseHygiene::default`](crate::station::safehouse::SafeHouseHygiene)).
    pub fn safe_house_hygiene(
        mut self,
        hygiene: crate::station::safehouse::SafeHouseHygiene,
    ) -> Self {
        self.0.hygiene = hygiene;
        self
    }

    /// Keeps the Station's sealing key in `dir`, beside its identity, instead of its state
    /// directory.
    pub fn sealing_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.0.sealing_dir = Some(dir.into());
        self
    }

    /// Asks the configuration source every `every` instead of [`DEFAULT_CONFIG_POLL`] whether
    /// the roster or `loadouts.toml` changed, and applies a change that passes the
    /// configuration checks without a restart. Zero stops asking: the Station runs what it
    /// started with.
    pub fn config_poll(mut self, every: Duration) -> Self {
        self.0.config_poll = every;
        self
    }

    /// Sets how long the Headquarters lease this Station holds lasts between renewals
    /// (default [`DEFAULT_LEASE`]): how long a standby control Station waits before taking
    /// over from a Headquarters that went dark. It must be positive and should span several
    /// half-second scheduler ticks.
    pub fn headquarters_lease(mut self, ttl: Duration) -> Self {
        self.0.headquarters_lease = ttl;
        self
    }

    /// Replaces the Station's capabilities.
    pub fn roles(mut self, roles: impl IntoIterator<Item = StationRole>) -> Self {
        self.0.roles = roles.into_iter().collect();
        self
    }

    /// Adds or replaces a placement label.
    pub fn label(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.0.labels.insert(key.into(), value.into());
        self
    }

    /// Pins the terminal provider this Station runs harnesses in. Without it the Station
    /// picks an available one that suits the harness: one without a terminal for a handler
    /// that declares JSON over standard input and output ([`HarnessStdio::Json`]), preferring
    /// [`DEFAULT_PIPE`](crate::DEFAULT_PIPE), else preferring [`DEFAULT_TERMINAL`]. A pin that
    /// gives a JSON harness a terminal is refused when the Mission starts. The Agent and its
    /// handler never name a provider.
    pub fn terminal(mut self, provider: impl Into<String>) -> Self {
        self.0.terminal = Some(provider.into());
        self
    }

    /// Declares a Theater this Station reaches, over any in `theaters.toml` with the same ID.
    /// The Station's own host is always reachable as the `local` Theater.
    pub fn theater(mut self, theater: Theater) -> Self {
        self.0.extra_theaters.push(theater);
        self
    }

    /// Issues credentials from `catalog` instead of the configuration directory's
    /// `loadouts.toml`: each Run gets its Agent's loadout secrets as leases.
    pub fn loadouts(mut self, catalog: crate::directorates::q::LoadoutCatalog) -> Self {
        self.0.credentials = self.0.credentials.into_builder().catalog(catalog).build();
        self
    }

    /// Logs Codex pool accounts in with `login` instead of running the pool's
    /// `login_command` ([`CommandLogin`](crate::directorates::q::CommandLogin)).
    pub fn account_login(
        mut self,
        login: impl crate::directorates::q::AccountLogin + 'static,
    ) -> Self {
        self.0.credentials = self
            .0
            .credentials
            .into_builder()
            .account_login(Arc::new(login))
            .build();
        self
    }

    /// Makes the per-Mission `CODEX_HOME` of Codex pool accounts under `dir` instead of
    /// `accounts` in the Station's state directory. Cleanup removes only the directories the
    /// Station made there.
    pub fn account_homes(mut self, dir: impl Into<PathBuf>) -> Self {
        self.0.credentials = self
            .0
            .credentials
            .into_builder()
            .account_homes(dir.into())
            .build();
        self
    }

    /// Reads the logins the harnesses on this host keep for the Station's user from `dir`
    /// instead of the process's home.
    #[cfg(test)]
    pub(crate) fn ambient_home(mut self, dir: impl Into<PathBuf>) -> Self {
        self.0.credentials = self
            .0
            .credentials
            .into_builder()
            .ambient_home(dir.into())
            .build();
        self
    }

    /// Samples the CPUs, load and memory of each Theater other than the Station's own host
    /// every `every` instead of [`DEFAULT_RESOURCES_EVERY`]. Zero stops these samples; the
    /// full requirements probe still takes one every 300 seconds.
    pub fn resources_every(mut self, every: Duration) -> Self {
        self.0.resources_every = every;
        self
    }

    /// Samples the processor queue behind a Windows host's load every `every` instead of
    /// [`DEFAULT_LOAD_SAMPLE_EVERY`]. Zero leaves the load unknown. A host that keeps a load
    /// average of its own ignores it.
    pub fn load_sample_every(mut self, every: Duration) -> Self {
        self.0.load_sample_every = every;
        self
    }
}

impl Default for StationConfig {
    fn default() -> Self {
        Self {
            roles: [StationRole::Control, StationRole::Execution]
                .into_iter()
                .collect(),
            labels: BTreeMap::new(),
            terminal: None,
            assistant_tools_url: None,
            extra_theaters: Vec::new(),
            theaters: Theaters::default(),
            credentials: credentials::CredentialDesk::default(),
            headquarters_lease: DEFAULT_LEASE,
            resources_every: DEFAULT_RESOURCES_EVERY,
            load_sample_every: DEFAULT_LOAD_SAMPLE_EVERY,
            config_poll: DEFAULT_CONFIG_POLL,
            hygiene: Default::default(),
            state_dir: None,
            sealing_dir: None,
            overlay_base: None,
            overlay_keeper: Arc::default(),
            key_file_notices: Vec::new(),
            node_hosting: None,
            node_links: Default::default(),
            node_handoff: Default::default(),
            bootstrap_refused: Vec::new(),
            bootstrap: None,
            protected_paths: Vec::new(),
            runner_pins: None,
            limits: Arc::default(),
            clone_missing_checkouts: true,
            checkout_clone_timeout: crate::directorates::m::config::StationOps::default()
                .clone_timeout
                .0,
            shares: Default::default(),
            share_program: None,
            #[cfg(feature = "cables-mcp")]
            secret_settings: Arc::default(),
        }
    }
}

/// Configuration for the daemon listener, plugins, and optional Universal Exports publisher.
pub struct ServeConfig {
    pub(super) address: SocketAddr,
    pub(super) plugin_paths: Vec<PathBuf>,
    pub(super) plugin_policy: Option<plugins::PluginPolicy>,
    pub(super) plugin_profile: Option<crate::PluginProfile>,
    pub(super) config_dir: Option<PathBuf>,
    pub(super) secrets_dir: Option<PathBuf>,
    pub(super) config_source: Option<Arc<dyn ConfigProvider>>,
    /// The configuration the program has already read, and the Station it was read for.
    pub(super) config_read: Option<(String, ConfigSnapshot)>,
    pub(super) registry: Option<Arc<dyn RegistryBackend>>,
    pub(super) station_id: Option<String>,
    pub(super) station: StationConfig,
    pub(super) max_concurrent_missions: usize,
    pub(super) watchdog: WatchdogConfig,
    /// System policy limits file read beside bootstrap, reloaded when changed.
    pub(super) system_policies: Option<crate::directorates::m::policies::SystemFile>,
    /// The effective policy shared with whatever the program checks moments with; the Station
    /// makes it the policy of its configuration at start and at each revision.
    pub(super) policy_handle: crate::directorates::m::policies::PolicyHandle,
    /// Bootstrap keys judged alongside configuration records when started from CLI.
    pub(super) bootstrap_keys: Option<crate::directorates::m::policies::views::BootstrapKeys>,
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    pub(super) peers: Option<Arc<crate::station::pairing::PeerService>>,
    #[cfg(feature = "publisher")]
    pub(super) publisher: Option<PublisherConfig>,
}

impl ServeConfig {
    /// Creates a daemon configuration with the default roster path and Mission capacity.
    pub fn new(address: SocketAddr) -> Self {
        Self {
            address,
            plugin_paths: Vec::new(),
            plugin_policy: None,
            plugin_profile: None,
            config_dir: None,
            secrets_dir: None,
            config_source: None,
            config_read: None,
            registry: None,
            station_id: None,
            station: StationConfig::default(),
            max_concurrent_missions: DEFAULT_MAX_CONCURRENT_MISSIONS,
            watchdog: WatchdogConfig::default(),
            system_policies: None,
            policy_handle: crate::directorates::m::policies::PolicyHandle::default(),
            bootstrap_keys: None,
            #[cfg(all(feature = "daemon", feature = "station-tls"))]
            peers: None,
            #[cfg(feature = "publisher")]
            publisher: None,
        }
    }

    /// Sets directories and library files scanned for AgentHandler and Terminal providers.
    pub fn plugin_paths(mut self, paths: impl IntoIterator<Item = PathBuf>) -> Self {
        self.plugin_paths = paths.into_iter().collect();
        self
    }

    /// Sets how the provider libraries on the plugin paths are checked before they load, in
    /// place of the policy built from the provider's `plugin` records (default: those pins,
    /// `strict` with any and `report` with none).
    pub fn plugin_policy(mut self, policy: plugins::PluginPolicy) -> Self {
        self.plugin_policy = Some(policy);
        self
    }

    /// Loads provider libraries under `profile` whatever the pins ask for: the host's own
    /// choice ([`PluginSettings::profile`](crate::bootstrap::PluginSettings)).
    #[must_use]
    pub fn plugin_profile(mut self, profile: crate::PluginProfile) -> Self {
        self.plugin_profile = Some(profile);
        self
    }

    /// Sets the configuration directory. The Station reads its Theaters, loadouts and Cable
    /// settings there, and its roster (`operations.toml`, `agents.toml`, `covers.toml`)
    /// unless [`ServeConfig::config_provider`] names another source.
    pub fn config_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.config_dir = Some(path.into());
        self
    }

    /// Sets the directory the Station's own secret backend reads relative secret files from
    /// (default: `secrets` in the configuration directory).
    #[must_use]
    pub fn secrets_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.secrets_dir = Some(path.into());
        self
    }

    /// Sets where the roster comes from instead of the configuration directory's TOML files.
    #[must_use]
    pub fn config_provider(mut self, source: Arc<dyn ConfigProvider>) -> Self {
        self.config_source = Some(source);
        self
    }

    /// Starts from `snapshot`, which the program has just read from the
    /// [`config_provider`](Self::config_provider) for Station `station`, so that a start reads
    /// the configuration once. What changed since is applied at the first poll, as any later
    /// change is. A Station of another ID reads for itself.
    #[must_use]
    pub fn config_read(mut self, station: impl Into<String>, snapshot: ConfigSnapshot) -> Self {
        self.config_read = Some((station.into(), snapshot));
        self
    }

    /// Sets the shared Registry. Without one, the daemon uses the
    /// [`FileRegistry`](crate::FileRegistry) in `registry` under its state directory.
    #[must_use]
    pub fn registry(mut self, registry: Arc<dyn RegistryBackend>) -> Self {
        self.registry = Some(registry);
        self
    }

    /// Sets the daemon's shared Registry and managed Agent Cable identity.
    pub fn station_id(mut self, station_id: impl Into<String>) -> Self {
        self.station_id = Some(station_id.into());
        self
    }

    /// Sets this daemon's Headquarters and execution capabilities and placement labels.
    #[must_use]
    pub fn station_config(mut self, station: StationConfig) -> Self {
        self.station = station;
        self
    }

    /// Sets the daemon's global Mission concurrency limit.
    pub fn max_concurrent_missions(mut self, limit: usize) -> Self {
        self.max_concurrent_missions = limit;
        self
    }

    /// Sets the thresholds used to detect stalled, blocked and looping Agent Runs.
    pub fn watchdog(mut self, watchdog: WatchdogConfig) -> Self {
        self.watchdog = watchdog;
        self
    }

    /// Listens for other Stations and pairs with them: the service a `[station.peers] listen`
    /// opens, whose desk the `/internal/pairing` routes decide at.
    #[cfg(all(feature = "daemon", feature = "station-tls"))]
    #[must_use]
    pub fn peers(mut self, peers: Arc<crate::station::pairing::PeerService>) -> Self {
        self.peers = Some(peers);
        self
    }

    /// Enables bounded lifecycle and terminal publication to Universal Exports.
    #[cfg(feature = "publisher")]
    pub fn publisher(mut self, config: PublisherConfig) -> Self {
        self.publisher = Some(config);
        self
    }

    /// Shares `handle` with whatever else of the program checks moments with the effective policy
    /// (a peer service, a sealing vault, provider libraries): the Station sets it to the policy of
    /// its configuration at start and at each revision.
    #[must_use]
    pub fn policy_handle(mut self, handle: crate::directorates::m::policies::PolicyHandle) -> Self {
        self.policy_handle = handle;
        self
    }

    /// Sets the system policy limits file read beside the bootstrap file.
    #[must_use]
    pub fn system_policies(mut self, system: crate::directorates::m::policies::SystemFile) -> Self {
        self.system_policies = Some(system);
        self
    }

    /// Sets the normalized bootstrap file keys judged with the Station's configuration.
    #[must_use]
    pub fn bootstrap_keys(
        mut self,
        keys: crate::directorates::m::policies::views::BootstrapKeys,
    ) -> Self {
        self.bootstrap_keys = Some(keys);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;

    use super::super::*;

    use crate::directorates::registry::store::FileRegistry;

    use std::fs;

    use std::sync::Mutex;

    #[tokio::test(flavor = "multi_thread")]
    async fn the_station_record_paces_check_ins_and_sizes_the_publication_queue() {
        let root = tempfile::tempdir().unwrap();
        let config_dir = root.path().join("config");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("station.toml"),
            "[scheduler]
check_in = 0.2

[publisher]
queue = 1
",
        )
        .unwrap();
        let snapshot = FileProvider::new(&config_dir).load("limits").unwrap();
        let mut config = ServeConfig::new(SocketAddr::from(([127, 0, 0, 1], 0)));
        apply_runtime(&mut config, &snapshot.settings.station).unwrap();
        let limits = config.station.limits();
        assert_eq!(limits.publisher.queue, 1);
        assert_eq!(limits.scheduler.check_in.0, Duration::from_millis(200));
        assert_eq!(
            limits.scheduler.interval,
            crate::station::limits::SchedulerLimits::default().interval
        );

        // A Station serving the record checks in five times a second; by default, once in 15. The
        // time counts from the first of them: a busy machine takes most of a minute to start one.
        // In the 25 s after it the default pace gives one more, the record's gives the rest.
        let registry = Arc::new(FileRegistry::open(root.path().join("registry")));
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let serving = tokio::spawn(serve_with_options(
            ServeConfig::new(SocketAddr::from(([127, 0, 0, 1], 0)))
                .config_dir(&config_dir)
                .registry(registry.clone())
                .station_id("limits")
                .station_config(
                    StationConfig::builder()
                        .state_dir(root.path().join("state"))
                        .build(),
                ),
            async move {
                let _ = stopped.await;
            },
        ));
        let mut seen = BTreeSet::new();
        let mut deadline = Instant::now() + Duration::from_secs(60);
        while seen.len() < 4 && Instant::now() < deadline {
            let started = !seen.is_empty();
            for station in registry.stations(DEFAULT_LEASE).unwrap_or_default() {
                seen.insert(station.seen().to_bits());
            }
            if !started && !seen.is_empty() {
                deadline = Instant::now() + Duration::from_secs(25);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = stop.send(());
        serving.await.unwrap().unwrap();
        assert!(seen.len() >= 4, "{} check-ins seen", seen.len());
    }

    #[test]
    fn headquarters_places_briefs_on_the_least_loaded_matching_execution_station() {
        let dir = tempfile::tempdir().unwrap();
        let registry_dir = dir.path().join("registry");
        let queued = registry_dir.join("new");
        fs::create_dir_all(&queued).unwrap();
        fs::write(
            dir.path().join("operations.toml"),
            "[operation.G]\nworkspace = { source = \"/srv/g\" }\nstation_labels = { gpu = \"yes\" }\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("agents.toml"),
            "[agent.007]\nhandler = \"mock-agent\"\n",
        )
        .unwrap();
        fs::write(
            queued.join("manual--busy.json"),
            r#"{"title":"Busy work","id":"busy","source":"manual","operation":"G","agent":"007"}"#,
        )
        .unwrap();
        fs::write(
            queued.join("manual--target.json"),
            r#"{"title":"Target work","id":"target","source":"manual","operation":"G","agent":"007"}"#,
        )
        .unwrap();
        fs::write(
            queued.join("manual--target-2.json"),
            r#"{"title":"Second target work","id":"target-2","source":"manual","operation":"G","agent":"007","stations":["worker-b"]}"#,
        )
        .unwrap();
        let intake = Arc::new(FileRegistry::open(&registry_dir));
        let info = |station: &str, roles: &[&str], gpu: Option<&str>, capacity: usize| {
            let mut labels = BTreeMap::from([
                ("station".to_owned(), station.to_owned()),
                ("host".to_owned(), station.to_owned()),
                ("os".to_owned(), "linux".to_owned()),
            ]);
            if let Some(gpu) = gpu {
                labels.insert("gpu".to_owned(), gpu.to_owned());
            }
            crate::wire::CheckIn {
                common: ai6_diptel::station::CheckIn {
                    roles: roles.iter().map(|role| (*role).to_owned()).collect(),
                    labels,
                    capacity,
                    ..Default::default()
                },
                theaters: Some(vec![crate::TheaterSummary::local()]),
                ..Default::default()
            }
        };
        intake
            .check_in("hq", info("hq", &["control"], None, 0))
            .unwrap();
        intake
            .check_in("worker-a", info("worker-a", &["execution"], Some("yes"), 2))
            .unwrap();
        intake
            .check_in("worker-b", info("worker-b", &["execution"], Some("yes"), 2))
            .unwrap();
        intake
            .claim_with_lease(
                Some("manual--busy"),
                "worker-a",
                DEFAULT_LEASE,
                crate::LeaseMeta {
                    mission_id: Some(("manual--busy").to_string()),
                    operation: Some(("G").to_string()),
                    agent: Some(("007").to_string()),
                    ..crate::LeaseMeta::default()
                },
            )
            .unwrap()
            .unwrap();
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::read_dir(dir.path()).unwrap()),
            intake,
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
            checkouts: Default::default(),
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

        publish_station_check_in(&state);
        schedule_intake_once(&state);

        let target = state.intake.lease("manual--target").unwrap().unwrap();
        assert_eq!(target.station(), "worker-b");
        assert_eq!(target.meta().operation.as_deref(), Some("G"));
        assert_eq!(target.meta().agent.as_deref(), Some("007"));
        let second_target = state.intake.lease("manual--target-2").unwrap().unwrap();
        assert_eq!(
            second_target.station(),
            "worker-b",
            "the Mission narrows the tie between equally loaded Stations to worker-b"
        );
        assert!(state.intake.list_new().unwrap().is_empty());
        assert!(state.missions.lock().unwrap().list().is_empty());
    }
}
