//! `ai6 theater serve`: the node as a process of its own, and the same node on the Station's own
//! threads when no such process holds the lock.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::audit::{AuditConfig, AuditEvents};
use super::gateway::{GATEWAY, GatewayStatus};
use super::lock::NodeLock;
use super::refresh::keep_fresh_from;
use super::serve::{NodeParts, Running, start};
use super::trust::{
    Described, LocalGrantNotice, NodeTrust, RegistrySource, Snapshot, Source, Trust, TrustConfig,
};
use super::{NodeError, key};
use crate::directorates::q::sealing::{
    CERTIFICATE_FILE, MARKS_FILE, Marks, REVOKED_FILE, SEALING_KEY_FILE, SIGNING_KEY_FILE,
    SealingKey, SigningKey, StationIdentity, TRUST_FILE, TrustFile, Vault,
};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::store::AuditRecord;
use crate::station::limits::NodeLimits;

/// Opens the Registry again each time it is asked for one: a node that starts while the Registry
/// is dark still comes up, and finds it when it returns.
pub type OpenRegistry = Arc<dyn Fn() -> io::Result<Arc<dyn RegistryBackend>> + Send + Sync>;

/// What the node process runs by.
#[non_exhaustive]
pub struct RunConfig {
    /// The Station's state directory.
    pub state_dir: PathBuf,
    /// The `[node]` table, as [`resolve`](super::settings::resolve) settled it.
    pub limits: NodeLimits,
    /// This Station's ID; empty before the Station has ever started, which leaves the node with
    /// the grants made on the host alone.
    pub station: String,
    /// Where the Registry is opened from; none leaves the node with the grants made on the host
    /// alone and what it kept.
    pub registry: Option<OpenRegistry>,
    /// The Station's sealing directory: its trust roots, which every document the Registry holds
    /// is checked against, and the key and certificate its node record and proofs are signed
    /// with. None believes no document of the Registry.
    pub sealing_dir: Option<PathBuf>,
    /// The directories the default grant confines file operations to.
    pub default_roots: Vec<String>,
    /// The Stations this host's bootstrap file names as Headquarters: when any is named, no other
    /// is, whatever the Registry says.
    pub headquarters_stations: Vec<String>,
    /// With none named, whether every eligible Station that holds the lease is Headquarters here.
    pub headquarters_any: bool,
    /// The bootstrap file the node runs with; the repairs asked of its host are given it.
    pub config_path: Option<PathBuf>,
    /// What the node lends to the fleet's Stations through the permission `git`; nothing when none.
    pub shares: Option<crate::station::share::Shares>,
    /// The Universal Exports this Station publishes to, which a node whose `dial` lists `gateway`
    /// keeps a link to; none for a Station that does not publish.
    #[cfg(feature = "publisher")]
    pub gateway: Option<super::gateway::NodeGateway>,
}

impl RunConfig {
    /// A node of the Station whose state is in `state_dir`, run by `limits`.
    #[must_use]
    pub fn new(state_dir: impl Into<PathBuf>, limits: NodeLimits) -> Self {
        Self {
            state_dir: state_dir.into(),
            limits,
            station: String::new(),
            registry: None,
            sealing_dir: None,
            default_roots: Vec::new(),
            headquarters_stations: Vec::new(),
            headquarters_any: true,
            config_path: None,
            shares: None,
            #[cfg(feature = "publisher")]
            gateway: None,
        }
    }

    /// The node lends what `shares` says to the fleet's Stations.
    #[must_use]
    pub fn shares(mut self, shares: crate::station::share::Shares) -> Self {
        self.shares = Some(shares);
        self
    }

    /// The Station publishes to `gateway`.
    #[cfg(feature = "publisher")]
    #[must_use]
    pub fn gateway(mut self, gateway: Option<super::gateway::NodeGateway>) -> Self {
        self.gateway = gateway;
        self
    }

    /// The node is `station`'s.
    #[must_use]
    pub fn station(mut self, station: impl Into<String>) -> Self {
        self.station = station.into();
        self
    }

    /// The Registry is opened by `open`.
    #[must_use]
    pub fn registry(mut self, open: OpenRegistry) -> Self {
        self.registry = Some(open);
        self
    }

    /// The node runs with the bootstrap file `path`.
    #[must_use]
    pub fn config_path(mut self, path: Option<PathBuf>) -> Self {
        self.config_path = path;
        self
    }

    /// The Station's trust roots and signing key are in `dir`.
    #[must_use]
    pub fn sealing_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.sealing_dir = Some(dir.into());
        self
    }

    /// The default grant confines file operations to `roots`.
    #[must_use]
    pub fn default_roots(mut self, roots: Vec<String>) -> Self {
        self.default_roots = roots;
        self
    }

    /// The node accepts `stations` as Headquarters, and no other.
    #[must_use]
    pub fn headquarters_stations(mut self, stations: Vec<String>) -> Self {
        self.headquarters_stations = stations;
        self
    }

    /// With no Station named, every eligible Station that holds the lease is Headquarters
    /// (`true`), or none is (`false`).
    #[must_use]
    pub fn headquarters_any(mut self, any: bool) -> Self {
        self.headquarters_any = any;
        self
    }
}

/// The Registry as a source that opens it when it can and starts over after a failure.
struct LazySource {
    open: OpenRegistry,
    described: Option<Described>,
    sealing_dir: Option<PathBuf>,
    skew: f64,
    held: Mutex<Option<RegistrySource>>,
    /// Why the trust roots could not be opened, as last said: every read opens them again.
    unopened: Mutex<Option<String>>,
}

/// The vault a node signs and checks with: this Station's sealing key and trust roots in `dir`,
/// and its signing key and certificate where it has them.
///
/// # Errors
///
/// The sealing key does not exist or cannot be read, or the marks or trust files cannot be opened.
pub fn open_node_vault(
    dir: &std::path::Path,
    registry: &Arc<dyn RegistryBackend>,
    station: &str,
) -> io::Result<Arc<Vault>> {
    let key = Arc::new(SealingKey::open_existing(&dir.join(SEALING_KEY_FILE))?);
    let marks = Arc::new(Marks::open(&dir.join(MARKS_FILE))?);
    let trust = TrustFile::open(&dir.join(TRUST_FILE))?
        .trust()?
        .into_builder()
        .revocations_kept(&dir.join(REVOKED_FILE))?
        .build();
    let mut builder = Vault::builder(Arc::clone(registry), station, key)
        .marks(marks)
        .trust(trust);
    if let Ok(answers) = SigningKey::open_existing(&dir.join(SIGNING_KEY_FILE)) {
        builder = builder.identity(StationIdentity::new(
            Arc::new(answers),
            Some(dir.join(CERTIFICATE_FILE)),
        ));
    }
    Ok(Arc::new(builder.build()))
}

impl LazySource {
    fn with<T>(&self, work: impl FnOnce(&RegistrySource) -> io::Result<T>) -> io::Result<T> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.is_none() {
            let registry = (self.open)()?;
            let station = self
                .described
                .as_ref()
                .map(|described| described.station.clone())
                .unwrap_or_default();
            let wanted = self.sealing_dir.is_some();
            let trust = match &self.sealing_dir {
                Some(dir) => match open_node_vault(dir, &registry, &station) {
                    Ok(vault) => {
                        self.unopened
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .take();
                        Some(NodeTrust::of_vault(vault))
                    }
                    Err(error) => {
                        let why = Some(error.to_string());
                        let mut said = self.unopened.lock().unwrap_or_else(PoisonError::into_inner);
                        if *said != why {
                            tracing::warn!(%error, "the node has no trust roots to check the Registry's documents against, so it believes none; this is said again only if the reason changes");
                            *said = why;
                        }
                        None
                    }
                },
                None => None,
            };
            let trusting = trust.is_some() || !wanted;
            let source =
                RegistrySource::new(registry, self.described.clone(), trust).clock_skew(self.skew);
            if !trusting {
                // No trust roots could be opened: this answer is given without them, and the next
                // read opens them again instead of believing nothing until the Registry fails.
                return work(&source);
            }
            *held = Some(source);
        }
        let result = work(held.as_ref().expect("opened above"));
        if result.is_err() {
            // The next read opens it again: a connection that failed is not trusted to work.
            *held = None;
        }
        result
    }
}

impl Source for LazySource {
    fn snapshot(&self, now: f64, floors: &BTreeMap<String, f64>) -> io::Result<Snapshot> {
        self.with(|source| source.snapshot(now, floors))
    }

    fn publish(&self) -> io::Result<()> {
        self.with(RegistrySource::publish)
    }

    fn audit_local_grant(&self, station: &str, notice: &LocalGrantNotice) -> io::Result<()> {
        self.with(|source| source.audit_local_grant(station, notice))
    }

    fn prove(&self, station: &str, peer: &str, seen_at: f64) -> io::Result<Option<String>> {
        self.with(|source| source.prove(station, peer, seen_at))
    }

    fn audit(&self, record: &AuditRecord) -> io::Result<()> {
        self.with(|source| source.audit(record))
    }
}

/// A Registry that is not there: every read fails, so the node answers from what it kept.
struct NoRegistry;

impl Source for NoRegistry {
    fn holds_registry(&self) -> bool {
        false
    }

    fn snapshot(&self, _now: f64, _floors: &BTreeMap<String, f64>) -> io::Result<Snapshot> {
        Err(io::Error::other("no Registry is configured for the node"))
    }

    fn audit_local_grant(&self, _station: &str, _notice: &LocalGrantNotice) -> io::Result<()> {
        Err(io::Error::other("no Registry is configured for the node"))
    }
}

/// The endpoints other nodes reach this one at: each `listen` endpoint, with a wildcard address
/// replaced by `host`. None for a node that only dials.
#[must_use]
pub fn advertised(listen: &[String], host: &str) -> Vec<String> {
    listen
        .iter()
        .map(|endpoint| {
            ["tcp://0.0.0.0:", "tcp://[::]:"]
                .iter()
                .find_map(|wildcard| endpoint.strip_prefix(wildcard))
                .map_or_else(|| endpoint.clone(), |port| format!("tcp://{host}:{port}"))
        })
        .collect()
}

/// The `ai6` the node runs, by absolute path: the node's own release under the install directory,
/// which `node` names and a rollback moves, else the program that is running.
fn own_program(install_dir: Option<&str>) -> String {
    let file = if cfg!(windows) { "ai6.exe" } else { "ai6" };
    match install_dir {
        Some(dir) => PathBuf::from(dir)
            .join("node")
            .join("bin")
            .join(file)
            .display()
            .to_string(),
        None => std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
    }
}

fn account() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
}

fn host_name() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "localhost".to_owned())
}

/// What the node answers by: its trust, made over the Registry when there is one. Its first read
/// is made before anything listens.
///
/// # Errors
///
/// The node's key cannot be made.
pub fn trust_for(config: &RunConfig) -> Result<Arc<Trust>, NodeError> {
    let node_id = key::id(&config.state_dir)?;
    let repair_id = key::repair_id(&config.state_dir)?;
    let source: Arc<dyn Source> = match (&config.registry, config.station.is_empty()) {
        (Some(open), false) => Arc::new(LazySource {
            open: Arc::clone(open),
            described: Some(Described {
                station: config.station.clone(),
                node_id: node_id.to_string(),
                repair_id: repair_id.to_string(),
                program: own_program(config.limits.install_dir.as_deref()),
                config: config
                    .config_path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
                endpoints: advertised(&config.limits.listen, &host_name()),
                account: account(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
            }),
            sealing_dir: config.sealing_dir.clone(),
            skew: config.limits.clock_skew.0.as_secs_f64(),
            held: Mutex::new(None),
            unopened: Mutex::new(None),
        }),
        _ => Arc::new(NoRegistry),
    };
    let trust = Trust::new({
        let mut trusting = TrustConfig::new(&config.state_dir, &config.station, source)
            .default_roots(config.default_roots.clone())
            .headquarters_grant(config.limits.headquarters_grant)
            .headquarters_stations(config.headquarters_stations.clone())
            .headquarters_any(config.headquarters_any)
            .cache_life(Some(config.limits.cache_life.0.as_secs_f64()))
            .strangers_kept(config.limits.strangers_kept as usize);
        if let Some(shares) = &config.shares {
            trusting = trusting.shares(shares.clone());
        }
        trusting
    });
    if !trust.holds_registry() && trust.current().is_none() {
        tracing::info!(
            "this node has no Registry to read grants from, so it answers by the grants made on \
             this host alone (`ai6 theater grant`). Nothing is wrong; name the Station and give it \
             a Registry to share grants"
        );
    }
    if let Err(error) = trust.refresh() {
        tracing::warn!(%error, "the node starts without the Registry's grants");
    }
    Ok(trust)
}

/// Starts the node over its trust and keeps the grants fresh and the links it dials up; the
/// caller holds the node lock.
///
/// # Errors
///
/// The node cannot start.
pub fn start_node(config: &RunConfig) -> Result<Running, NodeError> {
    let trust = trust_for(config)?;
    let events = AuditEvents::start(
        AuditConfig::new(
            &config.state_dir,
            &config.station,
            trust.clone(),
            trust.clone(),
        )
        .spool_max(config.limits.spool_max)
        .queue(config.limits.audit_queue as usize)
        .stranger_window(config.limits.stranger_window.0)
        .retry(config.limits.refresh.0),
    )
    .map_err(|error| NodeError::new(format!("the node's audit cannot start: {error}")))?;
    let mut node = start(
        NodeParts::new(
            &config.state_dir,
            config.limits.clone(),
            trust.clone(),
            trust.clone(),
        )
        .events(events),
    )?;
    // A first read that failed, or left nothing to answer by, is made again at once.
    let read_at_once = trust.dark() || trust.current().is_none();
    keep_fresh_from(
        &mut node,
        trust,
        config.limits.refresh.0,
        read_at_once,
        config.limits.dial.clone(),
        config.station.clone(),
    );
    let status = keep_gateway(config, &mut node);
    node.set_gateway(status);
    Ok(node)
}

/// Keeps the node linked to Universal Exports when `[node] dial` lists it, and tells how that goes.
fn keep_gateway(config: &RunConfig, node: &mut Running) -> GatewayStatus {
    if !config.limits.dial.iter().any(|entry| entry == GATEWAY) {
        return GatewayStatus::none("[node] dial does not list `gateway`");
    }
    if config.station.is_empty() {
        return GatewayStatus::none("the Station has no ID yet");
    }
    #[cfg(feature = "publisher")]
    if let Some(gateway) = config.gateway.clone() {
        return super::gateway::keep_linked(
            node,
            gateway,
            config.station.clone(),
            config.state_dir.clone(),
        );
    }
    let _ = node;
    let why = "no address of Universal Exports is known: set [unex] url";
    tracing::info!("the node keeps no link to Universal Exports: {why}");
    GatewayStatus::none(why)
}

/// Serves the node until `stop` is set. `ready` is called once the node listens.
///
/// # Errors
///
/// Another process holds the node lock, or the node cannot start; nothing is served then.
pub fn run(
    config: RunConfig,
    stop: &AtomicBool,
    ready: impl FnOnce(&Running),
) -> Result<(), NodeError> {
    let _lock = NodeLock::acquire(&config.state_dir)
        .map_err(|error| NodeError::new(format!("{}: {error}", config.state_dir.display())))?
        .ok_or_else(|| NodeError::new("another process already serves this Station's node"))?;
    let node = start_node(&config)?;
    ready(&node);
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(200));
    }
    node.stop();
    Ok(())
}
