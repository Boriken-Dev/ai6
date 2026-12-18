//! `ai6 theater serve`: the node as a process of its own, and the same node on the Station's own
//! threads when no such process holds the lock.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::audit::{AuditConfig, AuditEvents};
use super::lock::NodeLock;
use super::refresh::keep_fresh;
use super::serve::{NodeParts, Running, start};
use super::trust::{Described, RegistrySource, Signer, Snapshot, Source, Trust, TrustConfig};
use super::{NodeError, key};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::node_grants::NodeGrant;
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
    /// Signs the node's record with the Station's identity.
    pub signer: Option<Signer>,
    /// The directories the default grant confines file operations to.
    pub default_roots: Vec<String>,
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
            signer: None,
            default_roots: Vec::new(),
        }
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

    /// The node's record is signed by `signer`.
    #[must_use]
    pub fn signer(mut self, signer: Signer) -> Self {
        self.signer = Some(signer);
        self
    }

    /// The default grant confines file operations to `roots`.
    #[must_use]
    pub fn default_roots(mut self, roots: Vec<String>) -> Self {
        self.default_roots = roots;
        self
    }
}

/// The Registry as a source that opens it when it can and starts over after a failure.
struct LazySource {
    open: OpenRegistry,
    described: Option<Described>,
    signer: Option<Signer>,
    held: Mutex<Option<RegistrySource>>,
}

impl LazySource {
    fn with<T>(&self, work: impl FnOnce(&RegistrySource) -> io::Result<T>) -> io::Result<T> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.is_none() {
            *held = Some(RegistrySource::new(
                (self.open)()?,
                self.described.clone(),
                self.signer.clone(),
            ));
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
    fn snapshot(&self, now: f64) -> io::Result<Snapshot> {
        self.with(|source| source.snapshot(now))
    }

    fn publish(&self) -> io::Result<()> {
        self.with(RegistrySource::publish)
    }

    fn seed(&self, grant: &NodeGrant) -> io::Result<()> {
        self.with(|source| source.seed(grant))
    }

    fn audit_local_grant(&self, station: &str, peer: &str, at: f64) -> io::Result<()> {
        self.with(|source| source.audit_local_grant(station, peer, at))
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
    fn snapshot(&self, _now: f64) -> io::Result<Snapshot> {
        Err(io::Error::other("no Registry is configured for the node"))
    }

    fn seed(&self, _grant: &NodeGrant) -> io::Result<()> {
        Err(io::Error::other("no Registry is configured for the node"))
    }

    fn audit_local_grant(&self, _station: &str, _peer: &str, _at: f64) -> io::Result<()> {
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
    let source: Arc<dyn Source> = match (&config.registry, config.station.is_empty()) {
        (Some(open), false) => Arc::new(LazySource {
            open: Arc::clone(open),
            described: Some(Described {
                station: config.station.clone(),
                node_id: node_id.to_string(),
                endpoints: advertised(&config.limits.listen, &host_name()),
                account: account(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
            }),
            signer: config.signer.clone(),
            held: Mutex::new(None),
        }),
        _ => Arc::new(NoRegistry),
    };
    let trust = Trust::new(
        TrustConfig::new(&config.state_dir, &config.station, source)
            .default_roots(config.default_roots.clone()),
    );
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
    keep_fresh(
        &mut node,
        trust,
        config.limits.refresh.0,
        config.limits.dial.clone(),
        config.station.clone(),
    );
    Ok(node)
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
