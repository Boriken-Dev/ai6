//! The node's listeners and threads.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use bohio::config::ListenConfig;
use bohio::listen;
use bohio::node::{Grants, Keys, Node, NodeConfig, NodeEvents};
use bohio_client::dial::Address;
use coqui_peer::PeerId;

use super::NodeError;
use super::gateway::GatewayStatus;
use crate::station::limits::NodeLimits;

/// What a node is made from.
#[non_exhaustive]
pub struct NodeParts {
    /// The Station's state directory: the node's key, lock and files are under it.
    pub state_dir: PathBuf,
    /// The `[node]` table.
    pub limits: NodeLimits,
    /// Who is a peer.
    pub keys: Arc<dyn Keys>,
    /// What each peer may do.
    pub grants: Arc<dyn Grants>,
    /// Where the node's events go; Bohío's log lines when none.
    pub events: Option<Arc<dyn NodeEvents>>,
    /// Bohío's own settings for links, files and programs, each at its default.
    pub config: NodeConfig,
}

impl NodeParts {
    /// A node of `state_dir` and `limits` that answers by `keys` and `grants`.
    #[must_use]
    pub fn new(
        state_dir: impl Into<PathBuf>,
        limits: NodeLimits,
        keys: Arc<dyn Keys>,
        grants: Arc<dyn Grants>,
    ) -> Self {
        Self {
            state_dir: state_dir.into(),
            limits,
            keys,
            grants,
            events: None,
            config: NodeConfig::default(),
        }
    }

    /// The node's events go to `events`.
    #[must_use]
    pub fn events(mut self, events: Arc<dyn NodeEvents>) -> Self {
        self.events = Some(events);
        self
    }

    /// Bohío's settings for this node.
    #[must_use]
    pub fn config(mut self, config: NodeConfig) -> Self {
        self.config = config;
        self
    }
}

/// A node serving, stopped and joined when this is dropped.
#[derive(Debug)]
pub struct Running {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    id: PeerId,
    endpoints: Vec<String>,
    node: Arc<Node>,
    settings: Box<bohio_client::link::Settings>,
    gateway: GatewayStatus,
}

impl Running {
    /// The node's id, which a client pins.
    #[must_use]
    pub fn id(&self) -> PeerId {
        self.id
    }

    /// The endpoints the node listens on, as bound (a port asked for as 0 is the port it got).
    #[must_use]
    pub fn endpoints(&self) -> &[String] {
        &self.endpoints
    }

    /// The first TCP address the node listens on.
    #[must_use]
    pub fn tcp_address(&self) -> Option<SocketAddr> {
        self.endpoints
            .iter()
            .find_map(|endpoint| endpoint.strip_prefix("tcp://")?.parse().ok())
    }

    /// The node, for what runs beside the listeners (dials, the links it holds).
    #[must_use]
    pub fn node(&self) -> &Arc<Node> {
        &self.node
    }

    /// The node's link to Universal Exports: up, or why there is none.
    #[must_use]
    pub fn gateway(&self) -> &GatewayStatus {
        &self.gateway
    }

    /// The node's link to Universal Exports is told by `status`.
    pub(crate) fn set_gateway(&mut self, status: GatewayStatus) {
        self.gateway = status;
    }

    /// What a Station's own listeners give a Bohío socket to: this node.
    #[must_use]
    pub fn handoff(&self) -> super::shared_port::Handoff {
        super::shared_port::Handoff::to(Arc::clone(&self.node), *self.settings)
    }

    /// Whether the node's stop flag is set.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Runs `work` on a thread of its own with the node's stop flag; it is joined with the
    /// listeners.
    pub fn spawn(&mut self, work: impl FnOnce(&AtomicBool) + Send + 'static) {
        let stop = Arc::clone(&self.stop);
        self.threads.push(std::thread::spawn(move || work(&stop)));
    }

    /// Stops the node and waits for its threads.
    pub fn stop(mut self) {
        self.end();
    }

    fn end(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.end();
    }
}

/// Starts the node: its key is made when there is none, every `listen` endpoint is bound, and a
/// thread serves each.
///
/// # Errors
///
/// The key cannot be made, Bohío refuses the settings, or an endpoint cannot be bound; nothing is
/// left running then.
pub fn start(parts: NodeParts) -> Result<Running, NodeError> {
    let NodeParts {
        state_dir,
        limits,
        keys,
        grants,
        events,
        config,
    } = parts;
    let identity = super::key::open(&state_dir)?;
    let id = identity.peer_id();
    let mut node = Node::new(config.clone(), identity, keys, grants)
        .map_err(|error| NodeError::new(format!("the node's settings are refused: {error}")))?
        .with_path(std::env::var_os("PATH").unwrap_or_default());
    if let Some(events) = events {
        node = node.with_events(events);
    }
    let node = Arc::new(node);
    let settings = config.link.settings();
    let mut listening = Vec::new();
    let mut endpoints = Vec::new();
    for endpoint in &limits.listen {
        let entry = ListenConfig {
            endpoint: endpoint.clone(),
            ..ListenConfig::default()
        };
        let bound = listen::bind(&entry, &settings, None).map_err(|error| {
            // Named as `Address` prints it, which hides a query.
            let at = Address::parse(endpoint).map_or_else(
                |_| "a listen address".to_owned(),
                |address| address.to_string(),
            );
            let why = match error {
                bohio::node::NodeError::Listen { reason, .. } => reason,
                other => other.to_string(),
            };
            NodeError::new(format!("cannot listen on {at}: {why}"))
        })?;
        endpoints.push(bound.address().to_string());
        listening.push(bound);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let threads = listening
        .into_iter()
        .map(|bound| {
            let node = Arc::clone(&node);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                if let Err(error) = node.serve_listening(&bound, &stop) {
                    tracing::warn!(%error, "a node listener ended");
                }
            })
        })
        .collect();
    Ok(Running {
        stop,
        threads,
        id,
        endpoints,
        node,
        settings: Box::new(settings),
        gateway: GatewayStatus::none("this node was not given one"),
    })
}

/// How a process serves the node.
#[derive(Debug)]
pub enum Hosting {
    /// This process holds the node lock and serves.
    Serving(Running, super::lock::NodeLock),
    /// Another process holds the lock: nothing is served here.
    Elsewhere,
}

/// Serves the node in this process, as `make` starts it, when no other process holds the node lock
/// in `state_dir` (`ai6 serve` without the service).
///
/// # Errors
///
/// The lock cannot be made or the node cannot start.
pub fn host_unless_held(
    state_dir: &Path,
    make: impl FnOnce() -> Result<Running, NodeError>,
) -> Result<Hosting, NodeError> {
    let Some(lock) = super::lock::NodeLock::acquire(state_dir)
        .map_err(|error| NodeError::new(format!("{}: {error}", state_dir.display())))?
    else {
        return Ok(Hosting::Elsewhere);
    };
    Ok(Hosting::Serving(make()?, lock))
}
