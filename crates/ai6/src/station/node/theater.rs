//! Another Station's host as a Theater: its environment over that Station's node.
//!
//! `access = { station = "<id>" }` names a Station, never an address. Where its node listens and
//! the key it answers with are the signed record that Station published ([`StationNode`]); the
//! key this Station answers with is its own node key. What this Station may do on that host is
//! what the node's grants to it allow: a node that grants it nothing leaves the host unreachable,
//! with the grant to make named. Every command and terminal started there is audited first
//! ([`act::audited`]), and not run when the record cannot be written.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use agentic_host::environment::{Call, CallAnswer, State};
use agentic_host::{
    Directory, Environment, EnvironmentInfo, ExecStart, Process, ProcessSpawner, Terminal,
    TerminalOpen,
};
use agentic_host_bohio::node::{Node, NodeSettings};
use bohio_client::Open;
use cabuya::auth::Method;
use coqui_peer::PeerId;
use guatiao::Status;
use guatiao::library::{Object, ProviderError};

use super::act::{self, Act, ActError};
use super::audit::AuditSink;
use crate::directorates::q::host::bohio::Way;
use crate::directorates::q::transport::unsupported;
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::node_grants::NodeGrantStore as _;
use crate::directorates::registry::store::AuditRecord;
use crate::station::limits::NodeLimits;

/// The permissions this Station needs on the node of another Station for everything a Theater
/// there offers.
pub const NEEDS: [&str; 5] = ["info", "fs.read", "fs.write", "exec", "shell"];

/// The node this process serves, through which a node that only dials is reached: the links it
/// holds are the only way in to such a node.
#[derive(Clone, Default)]
pub struct NodeLinks(Arc<RwLock<Option<Arc<bohio::node::Node>>>>);

impl NodeLinks {
    /// Holds `node` as the one this process serves.
    pub fn set(&self, node: Arc<bohio::node::Node>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Some(node);
    }

    /// The link the node holds to `peer`, whichever side made it.
    fn peer(&self, peer: &PeerId) -> Option<Arc<dyn Open>> {
        let held = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let link = held.as_ref()?.peer(peer)?;
        Some(Arc::new(link))
    }
}

impl std::fmt::Debug for NodeLinks {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("NodeLinks")
    }
}

impl PartialEq for NodeLinks {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for NodeLinks {}

/// Where another Station's node answers and the key that proves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeAddress {
    /// Where it listens; none for a node that only dials.
    pub endpoint: Option<String>,
    /// The node's id, `sha256:` and 64 hex digits.
    pub node_id: String,
}

/// What a Theater on another Station's host needs from the Station that places it.
pub trait StationNodes: Send + Sync {
    /// This Station's ID.
    fn own(&self) -> &str;

    /// The file of this Station's node key, which the other node is shown.
    fn key_file(&self) -> PathBuf;

    /// How long dialing and proving a node take.
    fn timeout(&self) -> Duration;

    /// How long a node record read stands before it is read again.
    fn life(&self) -> Duration;

    /// `station`'s node, as that Station signed it into the Registry.
    ///
    /// # Errors
    ///
    /// Why it cannot be found: the Registry cannot be read, the Station published no node, or its
    /// record does not verify.
    fn address(&self, station: &str) -> Result<NodeAddress, String>;

    /// Where acts on the host are audited.
    fn sink(&self) -> Arc<dyn AuditSink>;

    /// The link a node of this process holds to `node`, for a node that only dials.
    fn held(&self, node: &PeerId) -> Option<Arc<dyn Open>> {
        let _ = node;
        None
    }
}

/// [`StationNodes`] over the Registry the Station keeps.
pub struct RegistryNodes {
    registry: Arc<dyn RegistryBackend>,
    own: String,
    state_dir: PathBuf,
    timeout: Duration,
    life: Duration,
    links: NodeLinks,
}

impl RegistryNodes {
    /// The nodes of the Stations in `registry`, asked as Station `own` whose node key is in
    /// `state_dir`. A record read stands for `life`, which is the node's own refresh interval
    /// unless [`RegistryNodes::with_life`] says otherwise.
    #[must_use]
    pub fn new(
        registry: Arc<dyn RegistryBackend>,
        own: impl Into<String>,
        state_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            registry,
            own: own.into(),
            state_dir: state_dir.into(),
            timeout: NodeSettings::default().connect_timeout.get(),
            life: NodeLimits::default().refresh.0,
            links: NodeLinks::default(),
        }
    }

    /// Bounds dialing and proving a node by `timeout`.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Reads a node record again after `life`.
    #[must_use]
    pub fn with_life(mut self, life: Duration) -> Self {
        self.life = life;
        self
    }

    /// Reaches a node that only dials through the links `links` holds.
    #[must_use]
    pub fn through(mut self, links: NodeLinks) -> Self {
        self.links = links;
        self
    }
}

impl StationNodes for RegistryNodes {
    fn own(&self) -> &str {
        &self.own
    }

    fn key_file(&self) -> PathBuf {
        super::key::path(&self.state_dir)
    }

    fn timeout(&self) -> Duration {
        self.timeout
    }

    fn life(&self) -> Duration {
        self.life
    }

    fn address(&self, station: &str) -> Result<NodeAddress, String> {
        if station == self.own {
            return Err(format!(
                "Station {station:?} is this one: its own host is the Theater `local`"
            ));
        }
        let node = self
            .registry
            .station_node(station)
            .map_err(|error| format!("the Registry cannot be read: {error}"))?
            .ok_or_else(|| {
                format!("Station {station:?} has published no node: it serves none, or has not started it")
            })?;
        crate::station::identity::check_station_node(&node, None).map_err(|()| {
            format!("the node record of Station {station:?} does not verify and is ignored")
        })?;
        Ok(NodeAddress {
            endpoint: node.endpoints.first().cloned(),
            node_id: node.node_id,
        })
    }

    fn sink(&self) -> Arc<dyn AuditSink> {
        Arc::new(RegistrySink(Arc::clone(&self.registry)))
    }

    fn held(&self, node: &PeerId) -> Option<Arc<dyn Open>> {
        self.links.peer(node)
    }
}

/// An audit sink that files into a Registry.
struct RegistrySink(Arc<dyn RegistryBackend>);

impl AuditSink for RegistrySink {
    fn record(&self, record: &AuditRecord) -> io::Result<()> {
        self.0.record_audit(record)
    }
}

/// The node record of one Station, the link that carries a node that only dials, and the node built
/// over them.
struct Resolved {
    address: NodeAddress,
    held: Option<Arc<dyn Open>>,
    node: Arc<Node>,
}

/// What was resolved for the node of one Station, and when.
struct Current {
    address: NodeAddress,
    held: Option<Arc<dyn Open>>,
    taken: Instant,
    node: Arc<Node>,
}

/// The host of another Station, as an environment: the programs, files and terminals its node
/// grants this Station.
pub struct StationHost {
    station: String,
    nodes: Arc<dyn StationNodes>,
    life: Duration,
    current: Mutex<Option<Current>>,
}

impl StationHost {
    /// The host of `station`; the node record is read again after `life`.
    #[must_use]
    pub fn new(station: impl Into<String>, nodes: Arc<dyn StationNodes>, life: Duration) -> Self {
        Self {
            station: station.into(),
            nodes,
            life,
            current: Mutex::new(None),
        }
    }

    fn title(&self) -> String {
        format!("Station {}", self.station)
    }

    /// The way to the node as it stands now, for what dials a link of its own.
    ///
    /// # Errors
    ///
    /// Why the node cannot be found.
    pub fn way(&self) -> Result<Way, String> {
        let Resolved { address, held, .. } = self.resolve()?;
        let server = address
            .node_id
            .parse::<PeerId>()
            .map_err(|_| format!("the node id of Station {:?} is not one", self.station))?;
        match (address.endpoint, held) {
            (Some(endpoint), _) => Ok(Way::Dial {
                endpoint,
                server,
                identity: self.nodes.key_file(),
                timeout: self.nodes.timeout(),
            }),
            (None, Some(link)) => Ok(Way::Held(link)),
            (None, None) => Err(self.dials_only()),
        }
    }

    fn dials_only(&self) -> String {
        format!(
            "Station {:?} publishes no endpoint: it dials, and this process holds no link from it",
            self.station
        )
    }

    /// The node record, the link that carries a node that only dials, and the node built over them;
    /// built again when the record changed or the held link ended.
    fn resolve(&self) -> Result<Resolved, String> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = &*current
            && held.taken.elapsed() < self.life
            && held.held.as_ref().is_none_or(|link| link.is_up())
        {
            return Ok(Resolved {
                address: held.address.clone(),
                held: held.held.clone(),
                node: Arc::clone(&held.node),
            });
        }
        let address = self.nodes.address(&self.station)?;
        if let Some(held) = current.as_mut()
            && held.address == address
            && held.held.as_ref().is_none_or(|link| link.is_up())
        {
            held.taken = Instant::now();
            return Ok(Resolved {
                address: held.address.clone(),
                held: held.held.clone(),
                node: Arc::clone(&held.node),
            });
        }
        let peer = address
            .node_id
            .parse::<PeerId>()
            .map_err(|_| format!("the node id of Station {:?} is not one", self.station))?;
        let identity = self.nodes.key_file();
        // The key is made private before a client library could make it any other way.
        crate::private_file::open_link_key(&identity, Method::DEFAULT)
            .map_err(|error| format!("{}: {error}", identity.display()))?;
        let mut settings = NodeSettings::default();
        settings.title = Some(self.title());
        settings.server = Some(address.node_id.clone());
        settings.identity = Some(path_text(&identity));
        let (node, held) = match &address.endpoint {
            Some(endpoint) => {
                settings.endpoint = Some(endpoint.clone());
                (Node::try_from(settings), None)
            }
            None => {
                let link = self.nodes.held(&peer).ok_or_else(|| self.dials_only())?;
                (Node::over(Arc::clone(&link), settings), Some(link))
            }
        };
        let node = Arc::new(node.map_err(|error| error.message().to_owned())?);
        *current = Some(Current {
            address: address.clone(),
            held: held.clone(),
            taken: Instant::now(),
            node: Arc::clone(&node),
        });
        Ok(Resolved {
            address,
            held,
            node,
        })
    }

    fn node(&self) -> Result<Arc<Node>, ProviderError> {
        self.resolve()
            .map(|resolved| resolved.node)
            .map_err(|reason| ProviderError::new(Status::GUATIAO_ERR_GONE, &reason))
    }

    /// The words that tell what to grant this Station on the node, when the node waits for it.
    fn grant_to_make(&self, detail: Option<String>) -> String {
        let id = crate::private_file::open_link_key(&self.nodes.key_file(), Method::DEFAULT)
            .map_or_else(
                |_| "this Station's node id".to_owned(),
                |key| key.peer_id().to_string(),
            );
        let command = format!("ai6 theater grant {id} --allow {}", NEEDS.join(","));
        let said = detail.map(|text| format!("{text}. ")).unwrap_or_default();
        format!(
            "{said}Station {station}'s node does not grant Station {own} what a Theater needs: on that host run `{command}`, or have a person with `station.host.grant` on station:{station} grant subject station:{own} {needs} through the gateway",
            station = self.station,
            own = self.nodes.own(),
            needs = NEEDS.join(", "),
        )
    }

    /// Writes the record of `verb` with `argv` before `call` runs; `call` does not run when the
    /// record cannot be written.
    fn audited<T>(
        &self,
        verb: &str,
        argv: &[String],
        call: impl FnOnce() -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        let actor = format!("station:{}", self.nodes.own());
        let act = Act::new(&actor, &self.station, verb, argv);
        act::audited(&*self.nodes.sink(), &act, call).map_err(|error| match error {
            ActError::NotAudited(error) => ProviderError::new(
                Status::GUATIAO_ERR_REFUSED,
                &format!("the act was refused: its audit record could not be written ({error})"),
            ),
            ActError::Failed(error) => error,
        })
    }
}

fn path_text(path: &Path) -> String {
    path.display().to_string()
}

/// The command a start asks for, in words: the program and its arguments, or the shell and its script.
fn command_of(request: &ExecStart) -> Vec<String> {
    if request.argv.is_empty() {
        vec![
            request.shell.clone().unwrap_or_else(|| "shell".to_owned()),
            request.script.clone().unwrap_or_default(),
        ]
    } else {
        request.argv.clone()
    }
}

impl Environment for StationHost {
    fn describe(&self) -> Result<EnvironmentInfo, ProviderError> {
        match self.resolve() {
            Ok(resolved) => {
                let mut info = resolved.node.describe()?;
                if info.state == State::Waiting {
                    info.detail = Some(self.grant_to_make(info.detail.take()));
                }
                Ok(info)
            }
            Err(reason) => {
                let mut info = EnvironmentInfo::new(self.title(), "unknown", "unknown");
                info.state = State::Down;
                info.detail = Some(reason);
                Ok(info)
            }
        }
    }

    fn spawner(&self) -> Result<Object<dyn ProcessSpawner>, ProviderError> {
        Err(unsupported(
            "a spawner on another Station's host: its programs start through the Theater",
        ))
    }

    fn start(&self, request: ExecStart) -> Result<Object<dyn Process>, ProviderError> {
        let node = self.node()?;
        self.audited("exec", &command_of(&request), || node.start(request))
    }

    fn open_dir(&self, path: &str) -> Result<Object<dyn Directory>, ProviderError> {
        self.node()?.open_dir(path)
    }

    fn open_terminal(&self, request: TerminalOpen) -> Result<Object<dyn Terminal>, ProviderError> {
        let node = self.node()?;
        let argv = request
            .program
            .as_ref()
            .map(|program| program.argv.clone())
            .unwrap_or_default();
        self.audited("terminal", &argv, || node.open_terminal(request))
    }

    fn call(&self, request: Call) -> Result<CallAnswer, ProviderError> {
        self.node()?.call(request)
    }
}

#[cfg(test)]
mod tests;
