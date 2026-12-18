//! Who may reach the node and what each may do: AI6's grants, answered at every connection and
//! stream.
//!
//! The Registry holds the grants ([`NodeGrant`](crate::directorates::registry::node_grants)) and
//! the signed record of each Station's node. The node reads them into a [`Snapshot`] every
//! `[node] refresh` and answers Bohío's `Keys` and `Grants` from it, so a grant taken away in the
//! Registry ends at the next refresh and the next re-check of a running stream. Two things keep
//! it answering when the Registry cannot be read: the last good snapshot, kept in the node's
//! directory, and the grants made on the host ([`local`](super::local)). With neither, nothing is
//! accepted: a question that cannot be answered is refused.

use std::collections::VecDeque;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use bohio::node::{Grants, GrantsError, Keys};
use bohio::policy::Grant;
use coqui_peer::{KeyMaterial, PeerId};
use serde::{Deserialize, Serialize};

use super::audit::{Actors, AuditSink};
use super::local::{LocalGrants, unix_now};
use super::{NodeError, grant, settings};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::node_grants::{
    BohioKey, BohioKeyState, HostAnswer, NodeGrant, NodeGrantStore as _, NodeScope, NodeSubject,
    StationNode,
};
use crate::directorates::registry::store::AuditRecord;

/// The last good snapshot, in the node's directory.
pub const CACHE_FILE: &str = "grants.json";

/// Most keys that proved themselves and were refused that the node remembers.
pub const STRANGERS_KEPT: usize = 64;

/// The audit action of a grant made on the host, recorded when the Registry answers again.
pub const LOCAL_GRANT_ACTION: &str = "station.host.grant.local";

/// The audit action of a key a person enrolled that a node saw complete a handshake.
pub const KEY_PROVED_ACTION: &str = "station.host.key.proved";

/// What the node reads from the Registry, whole.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    /// When it was read, as Unix seconds.
    pub taken_at: f64,
    /// The Stations' node records whose signature held.
    pub nodes: Vec<StationNode>,
    /// The grants not taken away.
    pub grants: Vec<NodeGrant>,
    /// The Station that held the Headquarters lease when it was read; none when it had expired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headquarters: Option<String>,
    /// The Bohío client keys people enrolled, pending and proven.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<BohioKey>,
    /// The gateway's answers to whether a person holds `station.host` on a Station.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<HostAnswer>,
}

impl Snapshot {
    /// Whether `other` holds the same facts, whenever it was read.
    fn same_facts(&self, other: &Self) -> bool {
        self.nodes == other.nodes
            && self.grants == other.grants
            && self.headquarters == other.headquarters
            && self.keys == other.keys
            && self.answers == other.answers
    }
}

/// Where the node reads and writes what lives in the Registry.
pub trait Source: Send + Sync {
    /// Everything the node asks of the Registry, at `now`.
    ///
    /// # Errors
    ///
    /// The Registry cannot be read.
    fn snapshot(&self, now: f64) -> io::Result<Snapshot>;

    /// Keeps this node's signed record current.
    ///
    /// # Errors
    ///
    /// The record cannot be signed or written.
    fn publish(&self) -> io::Result<()> {
        Ok(())
    }

    /// Makes `grant` once: a grant that was made before, or taken away, is not made again.
    ///
    /// # Errors
    ///
    /// The Registry cannot be written.
    fn seed(&self, grant: &NodeGrant) -> io::Result<()>;

    /// Records that a grant to `peer` was made on the host at `at`.
    ///
    /// # Errors
    ///
    /// The audit record cannot be written.
    fn audit_local_grant(&self, station: &str, peer: &str, at: f64) -> io::Result<()>;

    /// Takes `peer` as proved by a handshake seen at `seen_at` if a person enrolled it and the
    /// enrolment was still pending then; the person, when it was. A key nobody enrolled proves
    /// nothing.
    ///
    /// # Errors
    ///
    /// The Registry cannot be written, or the audit record of the proof cannot be.
    fn prove(&self, station: &str, peer: &str, seen_at: f64) -> io::Result<Option<String>> {
        let _ = (station, peer, seen_at);
        Ok(None)
    }

    /// Files `record` in the audit log.
    ///
    /// # Errors
    ///
    /// The Registry cannot be written.
    fn audit(&self, record: &AuditRecord) -> io::Result<()> {
        let _ = record;
        Err(io::Error::other("no Registry is configured for the node"))
    }
}

/// Signs a Station's node record with the Station's identity.
pub type Signer = Arc<dyn Fn(StationNode) -> Result<StationNode, String> + Send + Sync>;

/// How the node's record describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Described {
    /// The Station.
    pub station: String,
    /// The node's id.
    pub node_id: String,
    /// Where it can be reached.
    pub endpoints: Vec<String>,
    /// The account it runs as.
    pub account: String,
    /// The AI6 version.
    pub version: String,
}

/// The Registry as the node's source.
pub struct RegistrySource {
    registry: Arc<dyn RegistryBackend>,
    described: Option<Described>,
    signer: Option<Signer>,
}

impl RegistrySource {
    /// A source over `registry`. `described` and `signer` together keep the node's record
    /// published; without them it reads and does not publish.
    #[must_use]
    pub fn new(
        registry: Arc<dyn RegistryBackend>,
        described: Option<Described>,
        signer: Option<Signer>,
    ) -> Self {
        Self {
            registry,
            described,
            signer,
        }
    }
}

impl Source for RegistrySource {
    fn snapshot(&self, now: f64) -> io::Result<Snapshot> {
        let mut nodes = Vec::new();
        for node in self.registry.station_nodes()? {
            match crate::station::identity::check_station_node(&node, None) {
                Ok(()) => nodes.push(node),
                Err(()) => tracing::warn!(
                    station = %node.station,
                    "a Station's node record does not verify and is ignored"
                ),
            }
        }
        let headquarters = self
            .registry
            .headquarters()?
            .filter(|lease| lease.expires() > now)
            .map(|lease| lease.station().to_owned());
        Ok(Snapshot {
            taken_at: now,
            nodes,
            grants: self.registry.node_grants()?,
            headquarters,
            keys: self.registry.bohio_keys()?,
            answers: self.registry.host_answers()?,
        })
    }

    fn prove(&self, station: &str, peer: &str, seen_at: f64) -> io::Result<Option<String>> {
        let Some(key) = self.registry.bohio_key(peer)? else {
            return Ok(None);
        };
        let BohioKeyState::Pending { expires_at } = key.state else {
            return Ok(None);
        };
        if seen_at < key.enrolled_at || seen_at > expires_at {
            return Ok(None);
        }
        // The record is written before the key is taken: a proof that cannot be told is not made.
        let station = if station.is_empty() {
            "unknown"
        } else {
            station
        };
        let digest: String = peer
            .trim_start_matches("sha256:")
            .chars()
            .take(16)
            .collect();
        self.registry.record_audit(&AuditRecord {
            id: format!("host-key-proved-{digest}-{}", (seen_at * 1000.0) as u64),
            actor: format!("person:{}", key.person),
            action: KEY_PROVED_ACTION.to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{station}")),
            target: format!("station:{station} key={peer}"),
            at: unix_now(),
        })?;
        self.registry.prove_bohio_key(peer, seen_at)
    }

    fn audit(&self, record: &AuditRecord) -> io::Result<()> {
        self.registry.record_audit(record)
    }

    fn publish(&self) -> io::Result<()> {
        let (Some(described), Some(signer)) = (&self.described, &self.signer) else {
            return Ok(());
        };
        let wanted = StationNode::unsigned(
            &described.station,
            &described.node_id,
            described.endpoints.clone(),
            &described.account,
            &described.version,
            unix_now(),
        );
        if let Some(held) = self.registry.station_node(&described.station)?
            && held.same_node(&wanted)
            && crate::station::identity::check_station_node(&held, None).is_ok()
        {
            return Ok(());
        }
        let signed = signer(wanted).map_err(io::Error::other)?;
        self.registry.publish_station_node(&signed)
    }

    fn seed(&self, grant: &NodeGrant) -> io::Result<()> {
        self.registry.put_node_grant_once(grant).map(|_| ())
    }

    fn audit_local_grant(&self, station: &str, peer: &str, at: f64) -> io::Result<()> {
        let digest: String = peer
            .trim_start_matches("sha256:")
            .chars()
            .take(16)
            .collect();
        let record = AuditRecord {
            id: format!(
                "host-grant-local-{station}-{digest}-{}",
                (at * 1000.0) as u64
            ),
            actor: format!("station:{station}"),
            action: LOCAL_GRANT_ACTION.to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{station}")),
            target: peer.to_owned(),
            at: unix_now(),
        };
        self.registry.record_audit(&record)
    }
}

/// A key that proved itself and was refused.
#[derive(Debug, Clone, PartialEq)]
pub struct Stranger {
    /// Its id.
    pub peer: String,
    /// Where the connection came from, when known.
    pub source: Option<SocketAddr>,
    /// When it was seen, as Unix seconds.
    pub at: f64,
}

/// The seconds since the epoch.
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

/// What a node's trust is made from.
#[non_exhaustive]
pub struct TrustConfig {
    /// The Station's state directory.
    pub state_dir: PathBuf,
    /// This node's Station.
    pub station: String,
    /// Where the Registry's side of the answers comes from.
    pub source: Arc<dyn Source>,
    /// The directories the default grant confines file operations to.
    pub default_roots: Vec<String>,
    /// The time.
    pub clock: Clock,
}

impl TrustConfig {
    /// Trust for `station`'s node in `state_dir`, by `source`.
    #[must_use]
    pub fn new(
        state_dir: impl Into<PathBuf>,
        station: impl Into<String>,
        source: Arc<dyn Source>,
    ) -> Self {
        Self {
            state_dir: state_dir.into(),
            station: station.into(),
            source,
            default_roots: Vec::new(),
            clock: Arc::new(unix_now),
        }
    }

    /// The default grant confines file operations to `roots`.
    #[must_use]
    pub fn default_roots(mut self, roots: Vec<String>) -> Self {
        self.default_roots = roots;
        self
    }

    /// Reads time from `clock`.
    #[must_use]
    pub fn clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }
}

/// Keys and grants answered from the Registry's snapshot and the host's own grants.
pub struct Trust {
    station: String,
    local: LocalGrants,
    cache: PathBuf,
    source: Arc<dyn Source>,
    clock: Clock,
    default_roots: Vec<String>,
    snapshot: RwLock<Option<Arc<Snapshot>>>,
    seeded: AtomicBool,
    dark: AtomicBool,
    strangers: Mutex<VecDeque<Stranger>>,
}

impl std::fmt::Debug for Trust {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Trust")
            .field("station", &self.station)
            .finish_non_exhaustive()
    }
}

impl Trust {
    /// Trust that starts from the last good snapshot kept, when there is one.
    #[must_use]
    pub fn new(config: TrustConfig) -> Arc<Self> {
        let TrustConfig {
            state_dir,
            station,
            source,
            default_roots,
            clock,
        } = config;
        let cache = settings::dir(&state_dir).join(CACHE_FILE);
        let kept = read_cache(&cache).map(Arc::new);
        Arc::new(Self {
            station,
            local: LocalGrants::new(&state_dir),
            cache,
            source,
            clock,
            default_roots,
            dark: AtomicBool::new(kept.is_some()),
            snapshot: RwLock::new(kept),
            seeded: AtomicBool::new(false),
            strangers: Mutex::new(VecDeque::new()),
        })
    }

    /// The grants made on this host.
    #[must_use]
    pub fn local(&self) -> &LocalGrants {
        &self.local
    }

    /// The keys that proved themselves and were refused, newest last.
    #[must_use]
    pub fn strangers(&self) -> Vec<Stranger> {
        self.strangers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    /// Remembers that `peer` proved its key and was refused, newest last, up to
    /// [`STRANGERS_KEPT`].
    pub fn note_stranger(&self, peer: &PeerId, source: Option<SocketAddr>) {
        let mut seen = self
            .strangers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        seen.retain(|held| held.peer != peer.to_string());
        seen.push_back(Stranger {
            peer: peer.to_string(),
            source,
            at: (self.clock)(),
        });
        while seen.len() > STRANGERS_KEPT {
            seen.pop_front();
        }
    }

    /// Reads the Registry again. On success the node's record is current, the default grant is
    /// made once, grants made on the host are told to the Registry and the snapshot replaces the
    /// last one; on failure the last one stays and answers.
    ///
    /// # Errors
    ///
    /// The Registry cannot be read.
    pub fn refresh(&self) -> io::Result<()> {
        let now = (self.clock)();
        if let Err(error) = self.source.publish() {
            tracing::warn!(%error, "the node's record could not be published");
        }
        if !self.seeded.load(Ordering::SeqCst) {
            match self.source.seed(&self.default_grant(now)) {
                Ok(()) => self.seeded.store(true, Ordering::SeqCst),
                Err(error) => tracing::warn!(%error, "the default grant could not be made"),
            }
        }
        let snapshot = match self.source.snapshot(now) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.dark.store(true, Ordering::SeqCst);
                return Err(error);
            }
        };
        self.dark.store(false, Ordering::SeqCst);
        self.keep(snapshot);
        self.prove_strangers(now);
        self.tell_of_local_grants(now);
        Ok(())
    }

    /// Takes the keys a person enrolled that have since completed a handshake with this node as
    /// proved: the node saw the key prove itself, so its holder has the private key. The proof is
    /// the Registry's to keep; the snapshot is read again when one was made.
    fn prove_strangers(&self, now: f64) {
        let Some(snapshot) = self.current() else {
            return;
        };
        let mut proved = false;
        for stranger in self.strangers() {
            let pending = snapshot.keys.iter().any(|key| {
                key.id == stranger.peer
                    && matches!(key.state, BohioKeyState::Pending { expires_at }
                        if stranger.at >= key.enrolled_at && stranger.at <= expires_at)
            });
            if !pending {
                continue;
            }
            match self
                .source
                .prove(&self.station, &stranger.peer, stranger.at)
            {
                Ok(Some(_)) => proved = true,
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "a key a person enrolled could not be proved"),
            }
        }
        if proved && let Ok(fresh) = self.source.snapshot(now) {
            self.keep(fresh);
        }
    }

    /// Whether the last read of the Registry failed: answers come from the snapshot kept.
    #[must_use]
    pub fn dark(&self) -> bool {
        self.dark.load(Ordering::SeqCst)
    }

    /// The snapshot answers come from now.
    #[must_use]
    pub fn current(&self) -> Option<Arc<Snapshot>> {
        self.snapshot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn keep(&self, snapshot: Snapshot) {
        let mut held = self
            .snapshot
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let changed = held.as_ref().is_none_or(|old| !old.same_facts(&snapshot));
        if changed && let Err(error) = write_cache(&self.cache, &snapshot) {
            tracing::warn!(%error, "the node's grants could not be kept for a dark Registry");
        }
        *held = Some(Arc::new(snapshot));
    }

    /// The grant every Station gives Headquarters on its own node, once.
    fn default_grant(&self, now: f64) -> NodeGrant {
        let mut grant = NodeGrant::new(
            format!("default:{}", self.station),
            NodeScope::Station(self.station.clone()),
            NodeSubject::Headquarters,
            ["info", "fs.read", "fs.write", "exec", "shell", "session"]
                .map(str::to_owned)
                .to_vec(),
            format!("station:{}", self.station),
            now,
        );
        grant.fs_roots.clone_from(&self.default_roots);
        grant
    }

    fn tell_of_local_grants(&self, now: f64) {
        let Ok(all) = self.local.all() else { return };
        let untold: Vec<_> = all
            .iter()
            .filter(|held| !held.audited && held.live(now))
            .collect();
        let mut told = Vec::new();
        for held in untold {
            match self
                .source
                .audit_local_grant(&self.station, &held.peer, held.issued_at)
            {
                Ok(()) => told.push(held.peer.clone()),
                Err(error) => tracing::warn!(%error, "a local grant could not be audited"),
            }
        }
        if !told.is_empty()
            && let Err(error) = self.local.mark_audited(&told)
        {
            tracing::warn!(%error, "the local grants could not be marked as audited");
        }
    }

    /// The subjects `peer` is, by the snapshot: a Station whose signed node record names its
    /// key, and Headquarters when that Station holds the lease.
    fn subjects(&self, snapshot: &Snapshot, peer: &str, now: f64) -> Vec<NodeSubject> {
        let mut subjects = Vec::new();
        // A person's key counts once a node saw it complete a handshake, and only while the
        // gateway's latest answer says the person holds `station.host` on this Station: with no
        // answer, or one that lapsed, the key is refused.
        for key in snapshot
            .keys
            .iter()
            .filter(|key| key.id == peer && key.proven())
        {
            if snapshot.answers.iter().any(|answer| {
                answer.person == key.person && answer.station == self.station && answer.permits(now)
            }) {
                subjects.push(NodeSubject::Person(key.person.clone()));
            }
        }
        for node in snapshot.nodes.iter().filter(|node| node.node_id == peer) {
            subjects.push(NodeSubject::Station(node.station.clone()));
            if snapshot.headquarters.as_deref() == Some(node.station.as_str()) {
                subjects.push(NodeSubject::Headquarters);
            }
        }
        subjects
    }

    /// What `peer` may do: the Registry's grants that apply to its subjects on this node, and the
    /// host's own, together; none when nothing applies.
    ///
    /// # Errors
    ///
    /// The host's grants cannot be read.
    pub fn grant_of(&self, peer: &PeerId) -> io::Result<Option<Grant>> {
        let now = (self.clock)();
        let text = peer.to_string();
        let mut grants = Vec::new();
        if let Some(snapshot) = self.current() {
            let subjects = self.subjects(&snapshot, &text, now);
            for held in &snapshot.grants {
                if held.node.covers(&self.station)
                    && held.live(now)
                    && subjects.contains(&held.subject)
                {
                    match grant::build(
                        &held.allow,
                        &held.fs_roots,
                        &held.programs,
                        &held.forward_connect,
                        &held.forward_listen,
                    ) {
                        Ok(one) => grants.push(one),
                        Err(error) => {
                            tracing::warn!(grant = %held.id, %error, "a grant names something Bohío does not have")
                        }
                    }
                }
            }
        }
        if let Some(local) = self.local.grant_of(&text, now)? {
            grants.push(local);
        }
        Ok((!grants.is_empty()).then(|| grant::union(&grants)))
    }
}

impl Keys for Trust {
    fn is_accepted(&self, peer: &PeerId) -> bool {
        matches!(self.grant_of(peer), Ok(Some(_)))
    }

    fn stranger(&self, peer: &PeerId, _key: &KeyMaterial, source: Option<SocketAddr>) {
        self.note_stranger(peer, source);
    }
}

impl Actors for Trust {
    fn actor_of(&self, peer: &str) -> String {
        if let Some(snapshot) = self.current() {
            if let Some(node) = snapshot.nodes.iter().find(|node| node.node_id == peer) {
                let kind = if snapshot.headquarters.as_deref() == Some(node.station.as_str()) {
                    "headquarters"
                } else {
                    "station"
                };
                return format!("{kind}:{}", node.station);
            }
            if let Some(key) = snapshot
                .keys
                .iter()
                .find(|key| key.id == peer && key.proven())
            {
                return format!("person:{}", key.person);
            }
        }
        format!("unknown:{peer}")
    }
}

impl AuditSink for Trust {
    fn record(&self, record: &AuditRecord) -> io::Result<()> {
        self.source.audit(record)
    }
}

impl Grants for Trust {
    fn grant(&self, peer: &PeerId) -> Result<Grant, GrantsError> {
        match self.grant_of(peer) {
            Ok(Some(grant)) => Ok(grant),
            Ok(None) => Ok(Grant::none()),
            Err(_) => Err(GrantsError::new("the grants cannot be read")),
        }
    }
}

fn read_cache(path: &Path) -> Option<Snapshot> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_cache(path: &Path, snapshot: &Snapshot) -> Result<(), NodeError> {
    let bytes = serde_json::to_vec(snapshot).map_err(|error| NodeError::new(error.to_string()))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| NodeError::new(error.to_string()))?;
    }
    crate::private_file::replace(path, &bytes).map_err(|error| NodeError::new(error.to_string()))
}

#[cfg(test)]
mod tests;
