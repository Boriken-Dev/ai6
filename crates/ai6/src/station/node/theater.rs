//! A machine with a Bohío node as a Theater: its environment over that node.
//!
//! `access = { station = "<id>" }` names a Station, never an address. Where its node listens and
//! the key it answers with are the signed record that Station published
//! ([`StationNode`](crate::directorates::registry::node_grants::StationNode)); the key this Station
//! answers with is its own node key. What this Station may do on that host is what the node's
//! grants to it allow: a node that grants it nothing leaves the host unreachable, with the grant to
//! make named. Every command and terminal started there is audited first ([`act::audited`]), and
//! not run when the record cannot be written.
//!
//! `access = { node = { … } }` is the same for a node that is no Station's: the Theater's record
//! names where it listens and the id it must prove, and may name the Theater whose node carries the
//! link. An id that is a Station's is refused, naming the Station: its host has one form.
//!
//! `access = { sources = { … } }` is the same for a node made in this process ([`super::made`]).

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
use bohio_client::connect::Connection;
use cabuya::auth::{Identity, Method};
use coqui_peer::PeerId;
use guatiao::Status;
use guatiao::library::{Object, ProviderError};

use super::act::{self, Act, ActError};
use super::audit::AuditSink;
use super::carried;
use super::gateway::{self, ThroughGateway, Unlinked};
use super::local::unix_now;
use super::made::MadeNode;
use crate::directorates::m::theaters::NodeAccess;
use crate::directorates::q::host::bohio::{BohioReach, Way};
use crate::directorates::q::transport::unsupported;
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::node_grants::{Checker, NodeGrantStore as _, Role, check};
use crate::directorates::registry::store::AuditRecord;
use crate::station::limits::NodeLimits;

/// The permissions this Station needs on the node of another Station for everything a Theater
/// there offers.
pub const NEEDS: [&str; 5] = ["info", "fs.read", "fs.write", "exec", "shell"];

/// The ways in to a node that only dials: a link the node this process serves holds to it, or
/// Universal Exports, where that node keeps a link and so does this Station.
#[derive(Clone, Default)]
pub struct NodeLinks(Arc<RwLock<Ways>>);

#[derive(Default)]
struct Ways {
    node: Option<Arc<bohio::node::Node>>,
    gateway: Option<Arc<dyn ThroughGateway>>,
}

impl NodeLinks {
    /// Holds `node` as the one this process serves.
    pub fn set(&self, node: Arc<bohio::node::Node>) {
        self.0.write().unwrap_or_else(PoisonError::into_inner).node = Some(node);
    }

    /// Reaches nodes through `gateway`, over the link this Station holds to it.
    pub fn set_gateway(&self, gateway: Arc<dyn ThroughGateway>) {
        self.0
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .gateway = Some(gateway);
    }

    fn ways(&self) -> std::sync::RwLockReadGuard<'_, Ways> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// The link the node holds to `peer`, whichever side made it.
    fn peer(&self, peer: &PeerId) -> Option<Arc<dyn Open>> {
        let link = self.ways().node.as_ref()?.peer(peer)?;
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
    /// The `ai6` the node runs, by absolute path, when its record says.
    pub program: Option<String>,
    /// The bootstrap file the node runs with, when its record says.
    pub config: Option<String>,
}

/// What a Theater on another Station's host needs from the Station that places it.
pub trait StationNodes: Send + Sync {
    /// This Station's ID.
    fn own(&self) -> &str;

    /// The file of this Station's node key, which the other node is shown: a Theater's work on
    /// the other host is the Station's, and nothing more.
    fn key_file(&self) -> PathBuf;

    /// The file of this Station's repair key, which M's tools and people's repairs show the other
    /// node: it is Headquarters, while this Station holds the lease, and is used by nothing else.
    fn repair_key_file(&self) -> PathBuf;

    /// Bytes of a command an act's audit record keeps whole.
    fn command_audit_bytes(&self) -> usize {
        super::act::COMMAND_BYTES
    }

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

    /// The Station whose node or repair key `node` is, this one included; none when it is no
    /// Station's.
    ///
    /// # Errors
    ///
    /// Why that is not known: the node records or this Station's own key cannot be read.
    fn station_of(&self, node: &str) -> Result<Option<String>, String>;

    /// Where acts on the host are audited.
    fn sink(&self) -> Arc<dyn AuditSink>;

    /// The link a node of this process holds to `node`, for a node that only dials.
    fn held(&self, node: &PeerId) -> Option<Arc<dyn Open>> {
        let _ = node;
        None
    }

    /// The way through Universal Exports, for a node that only dials and that no node of this
    /// process holds a link to.
    fn gateway(&self) -> Option<Arc<dyn ThroughGateway>> {
        None
    }
}

/// [`StationNodes`] over the Registry the Station keeps.
pub struct RegistryNodes {
    registry: Arc<dyn RegistryBackend>,
    checker: Option<Arc<dyn Checker>>,
    floors: Mutex<std::collections::BTreeMap<String, f64>>,
    own: String,
    state_dir: PathBuf,
    timeout: Duration,
    life: Duration,
    links: NodeLinks,
    command_bytes: usize,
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
            checker: None,
            floors: Mutex::new(std::collections::BTreeMap::new()),
            own: own.into(),
            state_dir: state_dir.into(),
            timeout: NodeSettings::default().connect_timeout.get(),
            life: NodeLimits::default().refresh.0,
            links: NodeLinks::default(),
            command_bytes: super::act::COMMAND_BYTES,
        }
    }

    /// An act's audit record keeps `bytes` of its command whole.
    #[must_use]
    pub fn with_command_audit_bytes(mut self, bytes: usize) -> Self {
        self.command_bytes = bytes;
        self
    }

    /// Believes a node record only when `checker` (this Station's trust roots) vouches for its
    /// signature; with none, no record is believed.
    #[must_use]
    pub fn checked_by(mut self, checker: Arc<dyn Checker>) -> Self {
        self.checker = Some(checker);
        self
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

    /// Reaches a node that only dials by the ways `links` holds.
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

    fn repair_key_file(&self) -> PathBuf {
        super::key::repair_path(&self.state_dir)
    }

    fn command_audit_bytes(&self) -> usize {
        self.command_bytes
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
        let checker = self.checker.as_deref().ok_or_else(|| {
            format!(
                "this Station pins no root to check the node record of Station {station:?} \
                 against (https://boriken-dev.github.io/ai6/certificate-trust/#step-3)"
            )
        })?;
        check(
            &node,
            station,
            &Role::Station(station.to_owned()),
            checker,
            unix_now(),
        )
        .map_err(|why| {
            format!("the node record of Station {station:?} is not believed ({why}) and is ignored")
        })?;
        // An older record than the newest one seen is a copy put back: it is not followed.
        let at = node.seal.as_ref().map_or(0.0, |seal| seal.at);
        {
            let mut floors = self.floors.lock().unwrap_or_else(PoisonError::into_inner);
            let held = floors.entry(station.to_owned()).or_insert(f64::MIN);
            if at < *held {
                return Err(format!(
                    "the node record of Station {station:?} is older than one already seen and is ignored"
                ));
            }
            *held = at;
        }
        Ok(NodeAddress {
            endpoint: node.endpoints.first().cloned(),
            node_id: node.node_id,
            program: Some(node.program).filter(|text| !text.is_empty()),
            config: Some(node.config).filter(|text| !text.is_empty()),
        })
    }

    fn station_of(&self, node: &str) -> Result<Option<String>, String> {
        // This Station's own keys say so before it published a record.
        for file in [self.key_file(), self.repair_key_file()] {
            if !file.exists() {
                continue;
            }
            let key = crate::private_file::open_link_key(&file, Method::DEFAULT)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            if key.peer_id().to_string().eq_ignore_ascii_case(node) {
                return Ok(Some(self.own.clone()));
            }
        }
        self.registry
            .station_of_node(node)
            .map_err(|error| format!("the node records cannot be read: {error}"))
    }

    fn sink(&self) -> Arc<dyn AuditSink> {
        Arc::new(RegistrySink(Arc::clone(&self.registry)))
    }

    fn held(&self, node: &PeerId) -> Option<Arc<dyn Open>> {
        self.links.peer(node)
    }

    fn gateway(&self) -> Option<Arc<dyn ThroughGateway>> {
        self.links.ways().gateway.clone()
    }
}

/// An audit sink that files into a Registry.
struct RegistrySink(Arc<dyn RegistryBackend>);

impl AuditSink for RegistrySink {
    fn record(&self, record: &AuditRecord) -> io::Result<()> {
        self.0.record_audit(record)
    }
}

/// Where the node is, the link to it when this Station does not dial it, and the environment built
/// over them.
#[derive(Clone)]
struct Resolved {
    address: NodeAddress,
    held: Option<Held>,
    node: Arc<Node>,
}

/// The link to a node this Station does not dial itself.
#[derive(Clone)]
enum Held {
    /// One a node of this process holds.
    Node(Arc<dyn Open>),
    /// One this Station made through Universal Exports or another Theater's node.
    Linked(Arc<Connection>),
}

impl Held {
    fn is_up(&self) -> bool {
        match self {
            Self::Node(link) => link.is_up(),
            Self::Linked(link) => link.is_up(),
        }
    }

    fn link(&self) -> Arc<dyn Open> {
        match self {
            Self::Node(link) => Arc::clone(link),
            Self::Linked(link) => Arc::clone(link) as Arc<dyn Open>,
        }
    }
}

/// What was resolved for a node, and when.
struct Current {
    taken: Instant,
    /// The node did not answer when last asked: its address is looked up again after `life`.
    down: bool,
    resolved: Resolved,
}

/// Why a node cannot be used now.
struct Unreached {
    /// The node answers and waits for a grant to this Station.
    waiting: bool,
    text: String,
}

impl From<String> for Unreached {
    fn from(text: String) -> Self {
        Self {
            waiting: false,
            text,
        }
    }
}

/// Whose machine it is, which says where its node's address and id come from.
enum Whose {
    /// Another Station's: the record that Station signed into the Registry.
    Station(String),
    /// No Station's: the Theater's own record.
    Theater {
        id: String,
        access: NodeAccess,
        carrier: Option<Box<Carrier>>,
    },
    /// The Theater `id`'s, reached by its own sources: the node is made in this process.
    Sources {
        id: String,
        made: Arc<MadeNode>,
        node: Arc<Node>,
    },
}

/// The Theater whose node carries the link, and the link to that node.
struct Carrier {
    theater: String,
    reach: BohioReach,
}

impl Whose {
    fn named(&self) -> String {
        match self {
            Self::Station(station) => format!("Station {station:?}"),
            Self::Theater { id, .. } | Self::Sources { id, .. } => format!("Theater {id:?}"),
        }
    }
}

/// The machine of a node, another Station's host or one that is no Station's, as an environment:
/// the programs, files and terminals the node grants this Station.
pub struct StationHost {
    whose: Whose,
    nodes: Arc<dyn StationNodes>,
    repair: bool,
    life: Duration,
    current: Mutex<Option<Current>>,
}

impl StationHost {
    /// The host of `station`; the node record is read again after `life`.
    #[must_use]
    pub fn new(station: impl Into<String>, nodes: Arc<dyn StationNodes>, life: Duration) -> Self {
        Self::of(Whose::Station(station.into()), nodes, life)
    }

    /// The machine of Theater `id`, whose node is no Station's and is where `access` says. The
    /// node's name is looked up again after `life` when it does not answer.
    #[must_use]
    pub fn of_theater(
        id: impl Into<String>,
        access: NodeAccess,
        nodes: Arc<dyn StationNodes>,
        life: Duration,
    ) -> Self {
        let whose = Whose::Theater {
            id: id.into(),
            access,
            carrier: None,
        };
        Self::of(whose, nodes, life)
    }

    /// The machine of Theater `id`, which the node `made` for it reaches by the sources its record names.
    ///
    /// # Errors
    ///
    /// The environment refuses the settings it is given over the node.
    pub(crate) fn of_sources(
        id: impl Into<String>,
        made: Arc<MadeNode>,
        nodes: Arc<dyn StationNodes>,
    ) -> Result<Self, String> {
        let id = id.into();
        let mut settings = NodeSettings::default();
        settings.title = Some(format!("Theater {id}"));
        settings.server = Some(made.id().to_string());
        let link = Arc::clone(&made) as Arc<dyn Open>;
        let node = Node::over(link, settings).map_err(|error| error.message().to_owned())?;
        let node = Arc::new(node);
        let life = nodes.life();
        Ok(Self::of(Whose::Sources { id, made, node }, nodes, life))
    }

    fn of(whose: Whose, nodes: Arc<dyn StationNodes>, life: Duration) -> Self {
        Self {
            whose,
            nodes,
            repair: false,
            life,
            current: Mutex::new(None),
        }
    }

    /// The link is carried by the node of `theater`, which `reach` links to.
    #[must_use]
    pub(crate) fn carried_by(mut self, theater: impl Into<String>, reach: BohioReach) -> Self {
        if let Whose::Theater { carrier, .. } = &mut self.whose {
            *carrier = Some(Box::new(Carrier {
                theater: theater.into(),
                reach,
            }));
        }
        self
    }

    /// The host as a repair reaches it: dialed with this Station's repair key, which is
    /// Headquarters, and not with the node key a Theater's work uses.
    #[must_use]
    pub fn repairing(mut self) -> Self {
        self.repair = true;
        self
    }

    fn key_file(&self) -> PathBuf {
        if self.repair {
            self.nodes.repair_key_file()
        } else {
            self.nodes.key_file()
        }
    }

    fn title(&self) -> String {
        match &self.whose {
            Whose::Station(station) => format!("Station {station}"),
            Whose::Theater { id, .. } | Whose::Sources { id, .. } => format!("Theater {id}"),
        }
    }

    /// Where the node is now.
    fn address(&self) -> Result<NodeAddress, String> {
        match &self.whose {
            Whose::Station(station) => self.nodes.address(station),
            Whose::Theater { id, access, .. } => {
                self.is_no_stations(id, &access.server)?;
                Ok(NodeAddress {
                    endpoint: Some(access.endpoint.clone()),
                    node_id: access.server.clone(),
                    program: None,
                    config: None,
                })
            }
            Whose::Sources { made, .. } => Ok(NodeAddress {
                endpoint: None,
                node_id: made.id().to_string(),
                program: None,
                config: None,
            }),
        }
    }

    /// Refuses a Theater whose record gives the address of a Station's node: that host is reached as
    /// the Station's, by its signed record.
    fn is_no_stations(&self, theater: &str, server: &str) -> Result<(), String> {
        let whose = self.nodes.station_of(server).map_err(|why| {
            format!("whose node Theater {theater:?} names is not known, so it is not opened: {why}")
        })?;
        match whose {
            None => Ok(()),
            Some(station) if station == self.nodes.own() => Err(format!(
                "Theater {theater:?} names the node of this Station, {station:?}, by its address: \
                 its own host is the Theater `local`, and to other Stations `access = {{ station = {station:?} }}`"
            )),
            Some(station) => Err(format!(
                "Theater {theater:?} names the node of Station {station:?} by its address: a \
                 Station's host is reached with `access = {{ station = {station:?} }}`"
            )),
        }
    }

    fn peer(&self, address: &NodeAddress) -> Result<PeerId, String> {
        address
            .node_id
            .parse::<PeerId>()
            .map_err(|_| format!("the node id of {} is not one", self.whose.named()))
    }

    /// The way to the node as it stands now, for what dials a link of its own.
    ///
    /// # Errors
    ///
    /// Why the node cannot be found.
    pub fn way(&self) -> Result<Way, String> {
        if matches!(self.whose, Whose::Sources { .. }) {
            return Err(format!(
                "the node of {} is made for that Theater alone: no other link goes through it",
                self.whose.named()
            ));
        }
        let Resolved { address, held, .. } = self.resolve().map_err(|why| why.text)?;
        let server = self.peer(&address)?;
        match (held, address.endpoint) {
            (Some(Held::Node(link)), _) => Ok(Way::Held(link)),
            (Some(Held::Linked(link)), _) => Ok(Way::Linked(link)),
            (None, Some(endpoint)) => Ok(Way::Dial {
                endpoint,
                server,
                identity: self.key_file(),
                timeout: self.nodes.timeout(),
            }),
            (None, None) => Err(self.dials_only()),
        }
    }

    fn dials_only(&self) -> String {
        format!(
            "{} publishes no endpoint: it dials, and this process holds no link from it",
            self.whose.named()
        )
    }

    /// The node's address, the link to it when this Station does not dial it, and the environment
    /// built over them; built again when the address changed, the held link ended or the node did not
    /// answer.
    fn resolve(&self) -> Result<Resolved, Unreached> {
        if let Whose::Sources { node, .. } = &self.whose {
            return Ok(Resolved {
                address: self.address()?,
                held: None,
                node: Arc::clone(node),
            });
        }
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = &*current
            && held.taken.elapsed() < self.life
            && held.resolved.held.as_ref().is_none_or(Held::is_up)
        {
            return Ok(held.resolved.clone());
        }
        let address = self.address()?;
        if let Some(held) = current.as_mut()
            && !held.down
            && held.resolved.address == address
            && held.resolved.held.as_ref().is_none_or(Held::is_up)
        {
            held.taken = Instant::now();
            return Ok(held.resolved.clone());
        }
        let peer = self.peer(&address)?;
        let identity = self.key_file();
        // The key is made private before a client library could make it any other way.
        let key = crate::private_file::open_link_key(&identity, Method::DEFAULT)
            .map_err(|error| format!("{}: {error}", identity.display()))?;
        let mut settings = NodeSettings::default();
        settings.title = Some(self.title());
        settings.server = Some(address.node_id.clone());
        settings.identity = Some(path_text(&identity));
        let carrier = match &self.whose {
            Whose::Theater { carrier, .. } => carrier.as_deref(),
            Whose::Station(_) | Whose::Sources { .. } => None,
        };
        let (node, held) = match (&address.endpoint, carrier) {
            (Some(endpoint), Some(carrier)) => {
                let held = Held::Linked(self.link_through(carrier, endpoint, key, peer)?);
                (Node::over(held.link(), settings), Some(held))
            }
            (Some(endpoint), None) => {
                settings.endpoint = Some(endpoint.clone());
                (Node::try_from(settings), None)
            }
            (None, _) => {
                let held = match self.nodes.held(&peer) {
                    Some(link) => Held::Node(link),
                    None => Held::Linked(self.link_through_gateway(key, peer)?),
                };
                (Node::over(held.link(), settings), Some(held))
            }
        };
        let node = Arc::new(node.map_err(|error| error.message().to_owned())?);
        let resolved = Resolved {
            address,
            held,
            node,
        };
        *current = Some(Current {
            taken: Instant::now(),
            down: false,
            resolved: resolved.clone(),
        });
        Ok(resolved)
    }

    /// Keeps whether `node` answered when it was last asked.
    fn answered(&self, node: &Arc<Node>, state: &State) {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = current.as_mut()
            && Arc::ptr_eq(&held.resolved.node, node)
        {
            held.down = *state == State::Down;
        }
    }

    /// A link to `node` at `endpoint` through the node of another Theater.
    fn link_through(
        &self,
        carrier: &Carrier,
        endpoint: &str,
        key: Identity,
        node: PeerId,
    ) -> Result<Arc<Connection>, Unreached> {
        let link = carrier.reach.link().map_err(|why| {
            format!(
                "the node of Theater {:?}, which carries the link, is not reached: {}",
                carrier.theater,
                why.message()
            )
        })?;
        let timeout = self.nodes.timeout();
        carried::connect(&carrier.theater, link, endpoint, key, node, timeout)
            .map_err(|why| self.unlinked(why))
    }

    fn unlinked(&self, why: Unlinked) -> Unreached {
        match why {
            Unlinked::NoWay(why) => Unreached::from(why),
            Unlinked::NotAccepted => Unreached {
                waiting: true,
                text: self.grant_to_make(None),
            },
        }
    }

    /// A link to `node` through Universal Exports, for a node no node of this process holds a link
    /// to.
    fn link_through_gateway(
        &self,
        key: Identity,
        node: PeerId,
    ) -> Result<Arc<Connection>, Unreached> {
        let (Whose::Station(station), Some(gateway)) = (&self.whose, self.nodes.gateway()) else {
            return Err(self.dials_only().into());
        };
        gateway::connect(&*gateway, station, key, node, self.nodes.timeout()).map_err(|why| {
            self.unlinked(match why {
                Unlinked::NoWay(why) => {
                    Unlinked::NoWay(format!("{}, and {why}", self.dials_only()))
                }
                refused => refused,
            })
        })
    }

    fn node(&self) -> Result<Arc<Node>, ProviderError> {
        self.resolve()
            .map(|resolved| resolved.node)
            .map_err(|why| ProviderError::new(Status::GUATIAO_ERR_GONE, &why.text))
    }

    /// The words that tell what to grant this Station on the node, when the node waits for it.
    fn grant_to_make(&self, detail: Option<String>) -> String {
        let id = crate::private_file::open_link_key(&self.nodes.key_file(), Method::DEFAULT)
            .map_or_else(
                |_| "this Station's node id".to_owned(),
                |key| key.peer_id().to_string(),
            );
        let said = detail
            .as_ref()
            .map(|text| format!("{text}. "))
            .unwrap_or_default();
        let (own, allow) = (self.nodes.own(), NEEDS.join(","));
        match &self.whose {
            Whose::Sources { .. } => said.trim_end_matches(". ").to_owned(),
            Whose::Station(station) => format!(
                "{said}Station {station}'s node does not grant Station {own} what a Theater needs: on that host run `ai6 theater grant {id} --allow {allow}`, or have a person with `station.host.grant` on station:{station} grant subject station:{own} {needs} through the gateway",
                needs = NEEDS.join(", "),
            ),
            // The words of a node this Station dialed name the key and the command already.
            Whose::Theater { .. } if said.contains(&id) => said.trim_end_matches(". ").to_owned(),
            Whose::Theater { id: theater, .. } => format!(
                "{said}The node of Theater {theater} does not grant Station {own} what a Theater needs: on that machine run `bohio peer approve {id} --allow {allow}`; or the node that answered is not the one `server` names",
            ),
        }
    }

    /// Writes the record of `verb` with `argv` before `call` runs; `call` does not run when the
    /// record cannot be written.
    fn audited<T>(
        &self,
        verb: &str,
        argv: &[String],
        (cwd, env, stdin): (Option<&str>, &[String], bool),
        call: impl FnOnce() -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        let actor = format!("station:{}", self.nodes.own());
        // A machine that is no Station's is filed under the Station that reaches it, by its Theater.
        let (station, theater) = match &self.whose {
            Whose::Station(station) => (station.as_str(), None),
            Whose::Theater { id, .. } | Whose::Sources { id, .. } => {
                (self.nodes.own(), Some(id.as_str()))
            }
        };
        let act = Act::new(&actor, station, verb, argv)
            .target(theater)
            .cwd(cwd)
            .env(env)
            .stdin(stdin)
            .limit(self.nodes.command_audit_bytes());
        act::audited(&*self.nodes.sink(), &act, call).map_err(|error| match error {
            ActError::NotAudited(error) => ProviderError::new(
                Status::GUATIAO_ERR_REFUSED,
                &format!("the act was refused: its audit record could not be written ({error})"),
            ),
            ActError::Failed(error) => self.told(error),
        })
    }

    /// `error` as a made node tells it ([`MadeNode::told`]): a provider may quote the secret it was given.
    fn told(&self, error: ProviderError) -> ProviderError {
        match &self.whose {
            Whose::Sources { made, .. } => {
                let gone = error.status == Status::GUATIAO_ERR_GONE;
                ProviderError::new(error.status, &made.told(error.message(), gone))
            }
            _ => error,
        }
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
                self.answered(&resolved.node, &info.state);
                match (info.state, &self.whose) {
                    (State::Waiting, _) => {
                        info.detail = Some(self.grant_to_make(info.detail.take()));
                    }
                    (State::Down, Whose::Theater { access, .. }) => {
                        info.detail = Some(format!(
                            "the node {} was not reached at {}: {}",
                            access.server,
                            access.endpoint,
                            info.detail.take().unwrap_or_default()
                        ));
                    }
                    (State::Down, Whose::Sources { made, .. }) => {
                        info.detail = info.detail.map(|detail| made.told(&detail, true));
                    }
                    _ => {}
                }
                Ok(info)
            }
            Err(why) => {
                let mut info = EnvironmentInfo::new(self.title(), "unknown", "unknown");
                info.state = if why.waiting {
                    State::Waiting
                } else {
                    State::Down
                };
                info.detail = Some(why.text);
                Ok(info)
            }
        }
    }

    fn spawner(&self) -> Result<Object<dyn ProcessSpawner>, ProviderError> {
        Err(unsupported(
            "a spawner on a node's machine: its programs start through the Theater",
        ))
    }

    fn start(&self, request: ExecStart) -> Result<Object<dyn Process>, ProviderError> {
        let node = self.node()?;
        let env: Vec<String> = request.env.iter().map(|var| var.name.clone()).collect();
        let (cwd, stdin) = (request.cwd.clone(), request.stdin);
        self.audited(
            "exec",
            &command_of(&request),
            (cwd.as_deref(), &env, stdin),
            || node.start(request),
        )
    }

    fn open_dir(&self, path: &str) -> Result<Object<dyn Directory>, ProviderError> {
        self.node()?
            .open_dir(path)
            .map_err(|error| self.told(error))
    }

    fn open_terminal(&self, request: TerminalOpen) -> Result<Object<dyn Terminal>, ProviderError> {
        let node = self.node()?;
        let argv = request
            .program
            .as_ref()
            .map(|program| program.argv.clone())
            .unwrap_or_default();
        self.audited("terminal", &argv, (None, &[], false), || {
            node.open_terminal(request)
        })
    }

    fn call(&self, request: Call) -> Result<CallAnswer, ProviderError> {
        self.node()?.call(request)
    }
}

#[cfg(test)]
mod tests;
