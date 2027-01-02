//! Who may reach the node and what each may do: AI6's grants, answered at every connection and
//! stream.
//!
//! The Registry holds the signed documents ([`node_grants`](crate::directorates::registry::node_grants)):
//! the grants, the people's answers and the enrolled keys, signed by the gateway, and each
//! Station's node record, signed by that Station. The node reads them into a [`Snapshot`] every
//! `[node] refresh`, keeps what its own trust roots vouch for and answers Bohío's `Keys` and
//! `Grants` from it, so a grant taken away in the Registry ends at the next refresh and the next
//! re-check of a running stream. Whoever can write the Registry can write a document, never a
//! signature a pinned root vouches for: a document that does not verify is ignored and reported.
//!
//! Two things keep the node answering when the Registry cannot be read: the last good snapshot,
//! kept in the node's directory for `[node] cache_life` (past it only the host's own grants
//! answer), and the grants made on the host ([`local`](super::local)). With neither, nothing is
//! accepted: a question that cannot be answered is refused.

use std::collections::{BTreeMap, VecDeque};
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
use super::local::{LocalGrant, LocalGrants, unix_now};
use super::{NodeError, grant, settings};
use crate::directorates::q::sealing::Vault;
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::node_grants::{
    BohioKey, BohioKeyState, Checker, GrantDoc, HostAnswer, HostDocuments, NodeGrant,
    NodeGrantStore as _, NodeScope, NodeSubject, Role, Sealer, Signed, StationNode, check,
};
use crate::directorates::registry::node_seal::{VaultChecker, VaultSealer};
use crate::directorates::registry::store::AuditRecord;
use crate::station::share::Shares;

/// The last good snapshot, in the node's directory.
pub const CACHE_FILE: &str = "grants.json";

/// The replay and certificate-serial floors, in the node's directory: what the node has seen of
/// each document and of each signer's certificate, kept apart from the snapshot so a lost or aged
/// snapshot does not lose them.
pub const FLOORS_FILE: &str = "floors.json";

/// The audit action of a grant made on the host, recorded when the Registry answers again.
pub const LOCAL_GRANT_ACTION: &str = "station.host.grant.local";

/// The audit action of a key a person enrolled that a node saw complete a handshake.
pub const KEY_PROVED_ACTION: &str = "station.host.key.proved";

/// What the node reads from the Registry, whole, and has checked.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    /// When it was read, as Unix seconds.
    pub taken_at: f64,
    /// The Stations' node records whose signature held.
    pub nodes: Vec<StationNode>,
    /// The Stations whose certificate marks them Headquarters-eligible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub eligible: Vec<String>,
    /// The grants not taken away, whose signature held.
    pub grants: Vec<NodeGrant>,
    /// The Station that held the Headquarters lease when it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headquarters: Option<String>,
    /// When that lease ends, as Unix seconds; judged at each question, so a lease that lapsed in
    /// the dark ends there too.
    #[serde(default)]
    pub headquarters_until: f64,
    /// The Bohío client keys people enrolled, whose signature held; proven when a Station's
    /// signed proof held too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<BohioKey>,
    /// The gateway's answers to whether a person holds `station.host` on a Station.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<HostAnswer>,
    /// The newest signing time seen for each document (`family/key`): an older copy of it, put
    /// back by someone who can write the Registry, is ignored.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub floors: BTreeMap<String, f64>,
    /// The documents left out, each with why. Not kept.
    #[serde(skip)]
    pub refused: Vec<String>,
}

impl Snapshot {
    /// Whether `other` holds the same facts, whenever it was read.
    fn same_facts(&self, other: &Self) -> bool {
        self.nodes == other.nodes
            && self.eligible == other.eligible
            && self.grants == other.grants
            && self.headquarters == other.headquarters
            && self.headquarters_until.to_bits() == other.headquarters_until.to_bits()
            && self.keys == other.keys
            && self.answers == other.answers
            && self.floors == other.floors
    }

    /// The Station that holds the Headquarters lease at `now`.
    #[must_use]
    pub fn headquarters_at(&self, now: f64) -> Option<&str> {
        self.headquarters
            .as_deref()
            .filter(|_| now < self.headquarters_until)
    }
}

/// What a local grant told the Registry: the grant, in full, and who made it.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalGrantNotice {
    /// The grant, as the host's file says it.
    pub grant: LocalGrant,
    /// SHA-256 of the grant's content: what the node remembers as told.
    pub digest: String,
}

/// Where the node reads and writes what lives in the Registry.
pub trait Source: Send + Sync {
    /// Everything the node asks of the Registry, at `now`, checked. `floors` are the newest
    /// signing times the node saw before.
    ///
    /// # Errors
    ///
    /// The Registry cannot be read.
    fn snapshot(&self, now: f64, floors: &BTreeMap<String, f64>) -> io::Result<Snapshot>;

    /// Whether a Registry stands behind this source. A node that has none answers by the grants
    /// made on its host alone, which is how it starts with no configuration: nothing is wrong, and
    /// reading it again says nothing new.
    fn holds_registry(&self) -> bool {
        true
    }

    /// Keeps this node's signed record current.
    ///
    /// # Errors
    ///
    /// The record cannot be signed or written.
    fn publish(&self) -> io::Result<()> {
        Ok(())
    }

    /// Records that `notice` was made on the host.
    ///
    /// # Errors
    ///
    /// The audit record cannot be written.
    fn audit_local_grant(&self, station: &str, notice: &LocalGrantNotice) -> io::Result<()>;

    /// Takes `peer` as proved by a handshake seen at `seen_at` if a person enrolled it and the
    /// enrolment was still pending then, and signs this Station's proof of it; the person, when it
    /// was. A key nobody enrolled proves nothing.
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

/// How the node's record describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Described {
    /// The Station.
    pub station: String,
    /// The node's id.
    pub node_id: String,
    /// The id of the key this Station's repairs dial with.
    pub repair_id: String,
    /// Where it can be reached.
    pub endpoints: Vec<String>,
    /// The account it runs as.
    pub account: String,
    /// The AI6 version.
    pub version: String,
    /// The `ai6` the node runs, by absolute path.
    pub program: String,
    /// The bootstrap file it runs with.
    pub config: String,
}

/// What a node believes the Registry's documents by, and signs its own with.
#[derive(Clone)]
pub struct NodeTrust {
    /// Checks a document's signature against the roots this Station pins.
    pub checker: Arc<dyn Checker>,
    /// Signs this Station's own documents (its node record, the proof of a key); none when it holds
    /// no key to.
    pub sealer: Option<Arc<dyn Sealer>>,
    /// The vault whose revocations are read before a document is checked, when there is one.
    pub vault: Option<Arc<Vault>>,
}

impl NodeTrust {
    /// The trust of `vault`: its roots and revocations, and its key when it holds one.
    #[must_use]
    pub fn of_vault(vault: Arc<Vault>) -> Self {
        Self {
            checker: Arc::new(VaultChecker(Arc::clone(&vault))),
            sealer: Some(Arc::new(VaultSealer(Arc::clone(&vault)))),
            vault: Some(vault),
        }
    }
}

/// The Registry as the node's source, checked by the Station's own trust roots and signed with its
/// key.
pub struct RegistrySource {
    registry: Arc<dyn RegistryBackend>,
    described: Option<Described>,
    trust: Option<NodeTrust>,
    skew: f64,
}

impl RegistrySource {
    /// A source over `registry`. `described` and `trust` together keep the node's record
    /// published; without `trust` (the Station's trust roots) the source believes no document it
    /// reads.
    #[must_use]
    pub fn new(
        registry: Arc<dyn RegistryBackend>,
        described: Option<Described>,
        trust: Option<NodeTrust>,
    ) -> Self {
        Self {
            registry,
            described,
            trust,
            skew: DEFAULT_CLOCK_SKEW,
        }
    }

    /// A document signed more than `seconds` ahead of this node's clock is not believed.
    #[must_use]
    pub fn clock_skew(mut self, seconds: f64) -> Self {
        self.skew = seconds;
        self
    }
}

/// The most a node's clock and a signer's may differ, in seconds, before a document is not
/// believed: what [`assemble`] is given when nothing says otherwise.
pub const DEFAULT_CLOCK_SKEW: f64 = 300.0;

/// The key a certificate serial floor is kept under in [`Snapshot::floors`].
fn serial_key(subject: &str) -> String {
    format!("serial/{subject}")
}

/// The signers of every document in `docs` whose signature holds, by the role each document needs.
fn signers(docs: &HostDocuments, checker: &dyn Checker, now: f64) -> Vec<Signed> {
    let mut held = Vec::new();
    let mut take = |verdict: Result<Signed, String>| held.extend(verdict.ok());
    for (key, node) in &docs.nodes {
        take(check(
            node,
            key,
            &Role::Station(node.station.clone()),
            checker,
            now,
        ));
    }
    for (key, doc) in &docs.grants {
        take(match doc {
            GrantDoc::Live(grant) => check(grant.as_ref(), key, &Role::Gateway, checker, now),
            GrantDoc::Ended(end) => check(end, key, &Role::Gateway, checker, now),
        });
    }
    for (key, held_key) in &docs.keys {
        take(check(held_key, key, &Role::Gateway, checker, now));
        if let Some(proof) = &held_key.proof {
            take(check(
                proof,
                key,
                &Role::Station(proof.station.clone()),
                checker,
                now,
            ));
        }
    }
    for (key, answer) in &docs.answers {
        take(check(answer, key, &Role::Gateway, checker, now));
    }
    held
}

/// Reads `docs` into a snapshot of what `checker` vouches for, at `now`: a document that is not
/// signed by the role it needs, is kept under another key, was signed later than `now` plus `skew`
/// seconds, under a certificate older than one already seen for its signer, or is older than one
/// already seen is left out and named in `refused`.
#[must_use]
pub fn assemble(
    docs: &HostDocuments,
    checker: Option<&dyn Checker>,
    floors: &BTreeMap<String, f64>,
    now: f64,
    skew: f64,
) -> Snapshot {
    let mut snapshot = Snapshot {
        taken_at: now,
        floors: floors.clone(),
        ..Snapshot::default()
    };
    for key in &docs.unreadable {
        snapshot.refused.push(format!("{key}: unreadable"));
    }
    let Some(checker) = checker else {
        if !docs.nodes.is_empty() || !docs.grants.is_empty() || !docs.keys.is_empty() {
            snapshot.refused.push(
                "this Station pins no root to check the Registry's documents against \
                 (https://boriken-dev.github.io/ai6/certificate-trust/#step-3)"
                    .to_owned(),
            );
        }
        return snapshot;
    };
    // A newer certificate of a signer retires the older ones, wherever the newer one is seen: the
    // floors are raised before any document is judged.
    for signer in signers(docs, checker, now) {
        let held = snapshot
            .floors
            .entry(serial_key(&signer.subject))
            .or_insert(f64::MIN);
        *held = held.max(signer.serial as f64);
    }
    let serial_ok = |snapshot: &Snapshot, signed: &Signed| -> Result<(), String> {
        let newest = snapshot
            .floors
            .get(&serial_key(&signed.subject))
            .copied()
            .unwrap_or(0.0);
        if (signed.serial as f64) < newest {
            return Err(format!(
                "its signer {} is at certificate serial {}, and serial {newest:.0} was seen",
                signed.subject, signed.serial
            ));
        }
        Ok(())
    };
    let admit =
        |snapshot: &mut Snapshot, family: &str, key: &str, at: f64, signed: &Signed| -> bool {
            let id = format!("{family}/{key}");
            if at > now + skew {
                snapshot.refused.push(format!(
                    "{id}: signed {:.0} seconds ahead of this node's clock, which allows {skew:.0}",
                    at - now
                ));
                return false;
            }
            if let Err(why) = serial_ok(snapshot, signed) {
                snapshot.refused.push(format!("{id}: {why}"));
                return false;
            }
            let held = snapshot.floors.get(&id).copied().unwrap_or(f64::MIN);
            if at < held {
                snapshot
                    .refused
                    .push(format!("{id}: older than one already seen"));
                return false;
            }
            snapshot.floors.insert(id, at);
            true
        };
    for (key, node) in &docs.nodes {
        let role = Role::Station(node.station.clone());
        match check(node, key, &role, checker, now) {
            Ok(signed) => {
                let at = node.seal.as_ref().map_or(0.0, |seal| seal.at);
                if admit(&mut snapshot, "station_nodes", key, at, &signed) {
                    if signed.headquarters_eligible {
                        snapshot.eligible.push(node.station.clone());
                    }
                    snapshot.nodes.push(node.clone());
                }
            }
            Err(why) => snapshot.refused.push(format!("station_nodes/{key}: {why}")),
        }
    }
    drop_shared_keys(&mut snapshot);
    for (key, doc) in &docs.grants {
        let verdict = match doc {
            GrantDoc::Live(grant) => check(grant.as_ref(), key, &Role::Gateway, checker, now)
                .map(|signed| (signed, grant.seal.as_ref().map_or(0.0, |seal| seal.at))),
            GrantDoc::Ended(end) => check(end, key, &Role::Gateway, checker, now)
                .map(|signed| (signed, end.seal.as_ref().map_or(0.0, |seal| seal.at))),
        };
        match verdict {
            Ok((signed, at)) => {
                if admit(&mut snapshot, "node_grants", key, at, &signed)
                    && let GrantDoc::Live(grant) = doc
                {
                    snapshot.grants.push((**grant).clone());
                }
            }
            Err(why) => snapshot.refused.push(format!("node_grants/{key}: {why}")),
        }
    }
    for (key, held) in &docs.keys {
        match check(held, key, &Role::Gateway, checker, now) {
            Ok(signed) => {
                let at = held.seal.as_ref().map_or(0.0, |seal| seal.at);
                if !admit(&mut snapshot, "bohio_keys", key, at, &signed) {
                    continue;
                }
                let BohioKeyState::Pending { expires_at } = held.state else {
                    continue;
                };
                if snapshot
                    .nodes
                    .iter()
                    .any(|node| node.node_id == *key || node.repair_id == *key)
                {
                    snapshot.refused.push(format!(
                        "bohio_keys/{key}: a Station's signed record names the same key"
                    ));
                    continue;
                }
                let mut kept = held.clone();
                if let Some(proof) = &held.proof {
                    let role = Role::Station(proof.station.clone());
                    let holds = check(proof, key, &role, checker, now)
                        .is_ok_and(|signer| serial_ok(&snapshot, &signer).is_ok())
                        && proof.enrolled_at.to_bits() == held.enrolled_at.to_bits()
                        && proof.at >= held.enrolled_at
                        && proof.at <= expires_at
                        && proof.at <= now + skew;
                    if !holds {
                        snapshot.refused.push(format!(
                            "bohio_keys/{key}: its proof does not hold; the key counts as not proved"
                        ));
                        kept.proof = None;
                    }
                }
                snapshot.keys.push(kept);
            }
            Err(why) => snapshot.refused.push(format!("bohio_keys/{key}: {why}")),
        }
    }
    for (key, answer) in &docs.answers {
        match check(answer, key, &Role::Gateway, checker, now) {
            Ok(signed) => {
                let at = answer.seal.as_ref().map_or(0.0, |seal| seal.at);
                if admit(&mut snapshot, "node_people", key, at, &signed) {
                    snapshot.answers.push(answer.clone());
                }
            }
            Err(why) => snapshot.refused.push(format!("node_people/{key}: {why}")),
        }
    }
    snapshot
}

/// Leaves out the Station records that name a key another believed record names: a Station signs
/// its own record and may write any id into it, so a key two records claim is nobody's, and an act
/// by it could be audited under the wrong Station.
fn drop_shared_keys(snapshot: &mut Snapshot) {
    let mut named: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for node in &snapshot.nodes {
        let mut ids = vec![node.node_id.clone()];
        if !node.repair_id.is_empty() && node.repair_id != node.node_id {
            ids.push(node.repair_id.clone());
        }
        for id in ids {
            named.entry(id).or_default().push(node.station.clone());
        }
    }
    for (id, stations) in named {
        if stations.len() < 2 {
            continue;
        }
        for station in &stations {
            snapshot.nodes.retain(|node| node.station != *station);
            snapshot.eligible.retain(|held| held != station);
        }
        snapshot.refused.push(format!(
            "station_nodes: the key {id} is named by the records of {}; none of them is believed",
            stations.join(" and ")
        ));
    }
}

impl Source for RegistrySource {
    fn snapshot(&self, now: f64, floors: &BTreeMap<String, f64>) -> io::Result<Snapshot> {
        let docs = self.registry.host_documents()?;
        if let Some(vault) = self.trust.as_ref().and_then(|trust| trust.vault.as_ref()) {
            // Revocations are read first; a Registry that cannot give them leaves what is kept.
            let _ = vault
                .trust()
                .refresh_revocations(self.registry.as_ref(), now);
        }
        let mut snapshot = assemble(
            &docs,
            self.trust.as_ref().map(|trust| &*trust.checker),
            floors,
            now,
            self.skew,
        );
        if let Some(lease) = self.registry.headquarters()? {
            snapshot.headquarters = Some(lease.station().to_owned());
            snapshot.headquarters_until = lease.expires();
        }
        for why in &snapshot.refused {
            tracing::warn!(%why, "a document of the Registry is not believed");
        }
        Ok(snapshot)
    }

    fn prove(&self, station: &str, peer: &str, seen_at: f64) -> io::Result<Option<String>> {
        let Some(key) = self.registry.bohio_key(peer)? else {
            return Ok(None);
        };
        let BohioKeyState::Pending { expires_at } = key.state else {
            return Ok(None);
        };
        if key.proven() || seen_at < key.enrolled_at || seen_at > expires_at {
            return Ok(None);
        }
        let Some(sealer) = self.trust.as_ref().and_then(|trust| trust.sealer.as_ref()) else {
            return Err(io::Error::other(
                "this Station holds no key to sign the proof of a key with",
            ));
        };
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
            id: format!(
                "host-key-proved-{station}-{digest}-{}",
                (seen_at * 1000.0) as u64
            ),
            actor: format!("person:{}", key.person),
            action: KEY_PROVED_ACTION.to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{station}")),
            target: format!("station:{station} key={peer}"),
            at: unix_now(),
        })?;
        self.registry
            .prove_bohio_key(peer, seen_at, station, Some(&**sealer))
    }

    fn audit(&self, record: &AuditRecord) -> io::Result<()> {
        self.registry.record_audit(record)
    }

    fn publish(&self) -> io::Result<()> {
        let (Some(described), Some(trust)) = (&self.described, &self.trust) else {
            return Ok(());
        };
        let Some(sealer) = &trust.sealer else {
            return Ok(());
        };
        let now = unix_now();
        let wanted = StationNode::unsigned(
            &described.station,
            &described.node_id,
            described.endpoints.clone(),
            &described.account,
            &described.version,
            now,
        )
        .repairing(&described.repair_id)
        .running(&described.program, &described.config);
        let signed =
            crate::directorates::registry::node_grants::seal(wanted.clone(), &**sealer, now);
        // A record under the certificate before this one ends with that one's revocation, so a
        // renewed certificate signs it again while the old one still holds.
        let signer = signed
            .as_ref()
            .ok()
            .and_then(|signed| signed.seal.as_ref())
            .map(|seal| seal.signer.as_str());
        if let Some(held) = self.registry.station_node(&described.station)?
            && held.same_node(&wanted)
            && held.seal.as_ref().is_some_and(|seal| {
                now - seal.at < PUBLISH_AGAIN
                    && signer.is_none_or(|signer| signer == seal.signer)
                    && check(
                        &held,
                        &described.station,
                        &Role::Station(described.station.clone()),
                        &*trust.checker,
                        now,
                    )
                    .is_ok()
            })
        {
            return Ok(());
        }
        self.registry
            .publish_station_node(&signed.map_err(io::Error::other)?)
    }

    fn audit_local_grant(&self, station: &str, notice: &LocalGrantNotice) -> io::Result<()> {
        let grant = &notice.grant;
        let record = AuditRecord {
            id: format!(
                "host-grant-local-{station}-{}-{}",
                notice.digest.chars().take(16).collect::<String>(),
                uuid::Uuid::new_v4().simple()
            ),
            actor: format!("station:{station}"),
            action: LOCAL_GRANT_ACTION.to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{station}")),
            target: format!(
                "peer={} allow={} fs_roots={} programs={} forward_connect={} forward_listen={} \
                 expires_at={} issued_at={} made_by={} sha256={}",
                grant.peer,
                grant.allow.join(","),
                grant.fs_roots.join(","),
                grant.programs.join(","),
                grant.forward_connect.join(","),
                grant.forward_listen.join(","),
                grant
                    .expires_at
                    .map_or_else(|| "never".to_owned(), |end| end.to_string()),
                grant.issued_at,
                grant.made_by,
                notice.digest,
            ),
            at: unix_now(),
        };
        self.registry.record_audit(&record)
    }
}

/// A node record signed this long ago is signed again, though nothing in it changed: a record a
/// node cannot refresh is not believed for ever.
const PUBLISH_AGAIN: f64 = 12.0 * 3600.0;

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
    /// Whether Headquarters holds the default grant on this node.
    pub headquarters_grant: bool,
    /// The Stations this node accepts as Headquarters, named by its own bootstrap file: a Station
    /// whose certificate marks it eligible and that holds the lease is Headquarters here only when
    /// it is listed. Empty by default: then `headquarters_any` decides.
    pub headquarters_stations: Vec<String>,
    /// With no Station named, whether every Station whose certificate marks it eligible and that
    /// holds the lease is Headquarters here. On by default: the eligibility is a root's signature,
    /// which a writer of the Registry cannot make, so a lease row alone still makes no one.
    pub headquarters_any: bool,
    /// How long the last good snapshot answers, in seconds; none for ever.
    pub cache_life: Option<f64>,
    /// How many keys that proved themselves and were refused the node remembers.
    pub strangers_kept: usize,
    /// The time.
    pub clock: Clock,
    /// What this node lends to the Stations of the fleet through the permission `git`.
    pub shares: Option<Shares>,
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
            headquarters_grant: true,
            headquarters_stations: Vec::new(),
            headquarters_any: true,
            cache_life: None,
            strangers_kept: 64,
            clock: Arc::new(unix_now),
            shares: None,
        }
    }

    /// The node lends what `shares` says to the Stations whose signed node record names their key.
    #[must_use]
    pub fn shares(mut self, shares: Shares) -> Self {
        self.shares = Some(shares);
        self
    }

    /// The default grant confines file operations to `roots`.
    #[must_use]
    pub fn default_roots(mut self, roots: Vec<String>) -> Self {
        self.default_roots = roots;
        self
    }

    /// Whether Headquarters holds the default grant.
    #[must_use]
    pub fn headquarters_grant(mut self, held: bool) -> Self {
        self.headquarters_grant = held;
        self
    }

    /// The node accepts `stations` as Headquarters, and no other.
    #[must_use]
    pub fn headquarters_stations(mut self, stations: Vec<String>) -> Self {
        self.headquarters_stations = stations;
        self
    }

    /// With no Station named, every eligible Station that holds the lease is Headquarters here
    /// (`true`), or none is (`false`).
    #[must_use]
    pub fn headquarters_any(mut self, any: bool) -> Self {
        self.headquarters_any = any;
        self
    }

    /// The last good snapshot answers for `seconds` after it was read.
    #[must_use]
    pub fn cache_life(mut self, seconds: Option<f64>) -> Self {
        self.cache_life = seconds;
        self
    }

    /// Remembers `kept` keys that proved themselves and were refused.
    #[must_use]
    pub fn strangers_kept(mut self, kept: usize) -> Self {
        self.strangers_kept = kept;
        self
    }

    /// Reads time from `clock`.
    #[must_use]
    pub fn clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }
}

/// What the log says of one publication of the node's record ([`Trust::publication`]).
#[derive(Debug)]
pub(crate) enum Publication {
    /// It failed for a reason not said since the last time it was published.
    Said(io::Error),
    /// It was published, after a failure that was said.
    Back,
    /// Nothing new to say.
    Quiet,
}

/// Keys and grants answered from the Registry's snapshot and the host's own grants.
pub struct Trust {
    station: String,
    local: LocalGrants,
    cache: PathBuf,
    source: Arc<dyn Source>,
    clock: Clock,
    default_roots: Vec<String>,
    headquarters_grant: bool,
    headquarters_stations: Vec<String>,
    headquarters_any: bool,
    cache_life: Option<f64>,
    strangers_kept: usize,
    floors_file: PathBuf,
    floors: Mutex<BTreeMap<String, f64>>,
    /// Why the node's record was last not published, so a reason that keeps coming is said once.
    publish_said: Mutex<Option<String>>,
    snapshot: RwLock<Option<Arc<Snapshot>>>,
    dark: AtomicBool,
    strangers: Mutex<VecDeque<Stranger>>,
    shares: Option<Shares>,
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
            headquarters_grant,
            headquarters_stations,
            headquarters_any,
            cache_life,
            strangers_kept,
            clock,
            shares,
        } = config;
        let cache = settings::dir(&state_dir).join(CACHE_FILE);
        let floors_file = settings::dir(&state_dir).join(FLOORS_FILE);
        let kept = read_cache(&cache).map(Arc::new);
        let mut floors = read_floors(&floors_file).unwrap_or_default();
        if let Some(snapshot) = &kept {
            raise(&mut floors, &snapshot.floors);
        }
        // A node that never ran here has kept no floors: that is the first start, and what it does
        // then is its design, not a fault; so is a node with no Registry to hold floors for. A
        // snapshot or a floors file that is there and gives none is.
        let ran_here = kept.is_some() || (floors_file.exists() && source.holds_registry());
        if floors.is_empty() && ran_here {
            tracing::warn!(
                "this node holds no replay floors: it takes its first read of the Registry as the \
                 baseline, believes only documents not older than that read shows, and cannot tell \
                 an older copy put back before it"
            );
        }
        Arc::new(Self {
            station,
            local: LocalGrants::new(&state_dir),
            cache,
            source,
            clock,
            default_roots,
            headquarters_grant,
            headquarters_stations,
            headquarters_any,
            cache_life,
            strangers_kept,
            floors_file,
            floors: Mutex::new(floors),
            publish_said: Mutex::new(None),
            dark: AtomicBool::new(kept.is_some()),
            snapshot: RwLock::new(kept),
            strangers: Mutex::new(VecDeque::new()),
            shares,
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

    /// Remembers that `peer` proved its key and was refused, newest last, up to the most the
    /// node keeps.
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
        while seen.len() > self.strangers_kept {
            seen.pop_front();
        }
    }

    /// What the log says of a publication's outcome. The same reason every refresh is the state
    /// of this Station (it has no certificate, say), not a new event, so it is said once, and
    /// again only when the reason changes or after the record was published in between.
    pub(crate) fn publication(&self, outcome: io::Result<()>) -> Publication {
        let mut last = self
            .publish_said
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match outcome {
            Ok(()) if last.take().is_some() => Publication::Back,
            Ok(()) => Publication::Quiet,
            Err(error) if last.as_deref() == Some(error.to_string().as_str()) => Publication::Quiet,
            Err(error) => {
                *last = Some(error.to_string());
                Publication::Said(error)
            }
        }
    }

    /// Whether a Registry stands behind this node; see [`Source::holds_registry`].
    #[must_use]
    pub fn holds_registry(&self) -> bool {
        self.source.holds_registry()
    }

    /// Reads the Registry again. On success the node's record is current, grants made on the host
    /// are told to the Registry and the snapshot replaces the last one; on failure the last one
    /// stays and answers, for as long as `cache_life` lets it.
    ///
    /// # Errors
    ///
    /// The Registry cannot be read.
    pub fn refresh(&self) -> io::Result<()> {
        // One that kept a snapshot had a Registry once: that it has none now is told each time.
        if !self.source.holds_registry() && self.current().is_none() {
            return Ok(());
        }
        let now = (self.clock)();
        match self.publication(self.source.publish()) {
            Publication::Said(error) => {
                tracing::warn!(%error, "the node's record could not be published; this is said again only if the reason changes");
            }
            Publication::Back => tracing::info!("the node's record is published again"),
            Publication::Quiet => {}
        }
        let floors = self.floors();
        let snapshot = match self.source.snapshot(now, &floors) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.dark.store(true, Ordering::SeqCst);
                return Err(error);
            }
        };
        self.dark.store(false, Ordering::SeqCst);
        self.keep(snapshot);
        self.prove_strangers(now);
        self.tell_of_local_grants();
        Ok(())
    }

    /// Takes the keys a person enrolled that have since completed a handshake with this node as
    /// proved: the node saw the key prove itself, so its holder has the private key. The proof is
    /// this Station's, signed, and the Registry's to keep; the snapshot is read again when one was
    /// made.
    fn prove_strangers(&self, now: f64) {
        let Some(snapshot) = self.current() else {
            return;
        };
        let mut proved = false;
        for stranger in self.strangers() {
            let pending = snapshot.keys.iter().any(|key| {
                key.id == stranger.peer
                    && !key.proven()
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
        if proved {
            let floors = self.floors();
            if let Ok(fresh) = self.source.snapshot(now, &floors) {
                self.keep(fresh);
            }
        }
    }

    /// Whether the last read of the Registry failed: answers come from the snapshot kept.
    #[must_use]
    pub fn dark(&self) -> bool {
        self.dark.load(Ordering::SeqCst)
    }

    /// The snapshot answers come from now, whatever its age.
    #[must_use]
    pub fn current(&self) -> Option<Arc<Snapshot>> {
        self.snapshot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The snapshot answers come from at `now`: none when it is older than `cache_life`, which
    /// leaves the host's own grants alone.
    #[must_use]
    pub fn fresh(&self, now: f64) -> Option<Arc<Snapshot>> {
        let snapshot = self.current()?;
        match self.cache_life {
            Some(life) if now - snapshot.taken_at > life => None,
            _ => Some(snapshot),
        }
    }

    /// What the node has seen of each document and of each signer's certificate, kept on disk.
    #[must_use]
    pub fn floors(&self) -> BTreeMap<String, f64> {
        self.floors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn keep_floors(&self, seen: &BTreeMap<String, f64>) {
        let mut floors = self.floors.lock().unwrap_or_else(PoisonError::into_inner);
        let before = floors.clone();
        raise(&mut floors, seen);
        if *floors != before
            && let Err(error) = write_floors(&self.floors_file, &floors)
        {
            tracing::warn!(%error, "the node's replay floors could not be kept");
        }
    }

    fn keep(&self, snapshot: Snapshot) {
        self.keep_floors(&snapshot.floors);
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

    /// What Headquarters holds on this node unless a person's grant says otherwise: the node's own
    /// grant, made by the node and signed by nobody. It is never in the Registry, so nothing
    /// written there adds to it.
    #[must_use]
    pub fn default_grant(&self) -> NodeGrant {
        let mut grant = NodeGrant::new(
            format!("default:{}", self.station),
            NodeScope::Station(self.station.clone()),
            NodeSubject::Headquarters,
            ["info", "fs.read", "fs.write", "exec", "shell", "session"]
                .map(str::to_owned)
                .to_vec(),
            format!("station:{}", self.station),
            0.0,
        );
        grant.fs_roots.clone_from(&self.default_roots);
        grant
    }

    /// What every Station whose signed node record names a key holds on this node, as its own: no
    /// permission, only acceptance, so the link it dials is let in and every stream over it is
    /// judged by that Station's own grants. Not even `info`: Bohío describes the host to a peer
    /// holding it, and a Theater would read that as programs, files and terminals it may use.
    /// It is never in the Registry, so nothing written there adds to it.
    fn station_link_grant(&self, subject: NodeSubject) -> NodeGrant {
        NodeGrant::new(
            format!("link:{}:{subject}", self.station),
            NodeScope::Station(self.station.clone()),
            subject,
            Vec::new(),
            format!("station:{}", self.station),
            0.0,
        )
    }

    fn tell_of_local_grants(&self) {
        let seen = match self.local.seen() {
            Ok(seen) => seen,
            Err(error) => {
                tracing::warn!(%error, "the local grants cannot be read, so they are not told");
                return;
            }
        };
        let mut told = self.local.told();
        let mut changed = false;
        for notice in seen {
            if told.contains(&notice.digest) {
                continue;
            }
            match self.source.audit_local_grant(&self.station, &notice) {
                Ok(()) => {
                    told.insert(notice.digest);
                    changed = true;
                }
                Err(error) => tracing::warn!(%error, "a local grant could not be audited"),
            }
        }
        if changed && let Err(error) = self.local.remember_told(&told) {
            tracing::warn!(%error, "the local grants told could not be kept");
        }
    }

    /// Whether `station` is Headquarters on this node at `now`: this node's bootstrap file names
    /// it (or, with none named and `headquarters_any`, any Station), its signed record's
    /// certificate marks it eligible, and it holds the lease. The lease row alone is a Registry
    /// writer's to write, and so is a record's claim to be eligible: only a root's signature on the
    /// certificate makes a Station eligible, so a writer of the Registry never makes one Headquarters.
    fn is_headquarters(&self, snapshot: &Snapshot, station: &str, now: f64) -> bool {
        let chosen = if self.headquarters_stations.is_empty() {
            self.headquarters_any
        } else {
            self.headquarters_stations
                .iter()
                .any(|named| named == station)
        };
        chosen
            && snapshot.eligible.iter().any(|held| held == station)
            && snapshot.headquarters_at(now) == Some(station)
    }

    /// The subjects `peer` is, by the snapshot: a Station whose signed node record names its key;
    /// and Headquarters, only for the repair key a Headquarters-eligible Station's signed record
    /// names, while that Station holds the lease.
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
        for node in &snapshot.nodes {
            if node.node_id == peer {
                subjects.push(NodeSubject::Station(node.station.clone()));
            }
            if !node.repair_id.is_empty()
                && node.repair_id == peer
                && self.is_headquarters(snapshot, &node.station, now)
            {
                subjects.push(NodeSubject::Headquarters);
            }
        }
        subjects
    }

    /// What `peer` may do: the Registry's grants that apply to its subjects on this node, the node's
    /// own default for Headquarters, and the host's own, together; none when nothing applies.
    /// A file of host grants that cannot be read is reported and leaves the others in force.
    ///
    /// # Errors
    ///
    /// Never; the type keeps the question that can fail apart from the answer none.
    pub fn grant_of(&self, peer: &PeerId) -> io::Result<Option<Grant>> {
        let now = (self.clock)();
        let text = peer.to_string();
        let mut grants = Vec::new();
        if let Some(snapshot) = self.fresh(now) {
            let subjects = self.subjects(&snapshot, &text, now);
            let mut defaults: Vec<NodeGrant> = self
                .headquarters_grant
                .then(|| self.default_grant())
                .into_iter()
                .collect();
            defaults.extend(
                subjects
                    .iter()
                    .filter(|subject| matches!(subject, NodeSubject::Station(_)))
                    .map(|subject| self.station_link_grant(subject.clone())),
            );
            // Git and the folders it may use, lent to the fleet's Stations and to no one else.
            if let Some(shares) = &self.shares {
                for subject in &subjects {
                    if let NodeSubject::Station(station) = subject
                        && let Some(lent) = shares.grant(station)
                    {
                        grants.push(lent);
                    }
                }
            }
            let held = snapshot
                .grants
                .iter()
                .chain(defaults.iter())
                .filter(|held| {
                    held.node.covers(&self.station)
                        && held.live(now)
                        && subjects.contains(&held.subject)
                });
            for held in held {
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
        match self.local.grant_of(&text, now) {
            Ok(Some(local)) => grants.push(local),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "the grants made on this host cannot be read and are left out")
            }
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
        let now = (self.clock)();
        if let Some(snapshot) = self.fresh(now) {
            if let Some(node) = snapshot.nodes.iter().find(|node| node.node_id == peer) {
                return format!("station:{}", node.station);
            }
            if let Some(node) = snapshot
                .nodes
                .iter()
                .find(|node| !node.repair_id.is_empty() && node.repair_id == peer)
            {
                let kind = if self.is_headquarters(&snapshot, &node.station, now) {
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

/// The floors file's content.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FloorsFile {
    floors: BTreeMap<String, f64>,
}

/// Raises each floor of `held` to the higher of it and `seen`'s.
fn raise(held: &mut BTreeMap<String, f64>, seen: &BTreeMap<String, f64>) {
    for (id, at) in seen {
        let floor = held.entry(id.clone()).or_insert(*at);
        *floor = floor.max(*at);
    }
}

fn read_floors(path: &Path) -> Option<BTreeMap<String, f64>> {
    let file: FloorsFile = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    Some(file.floors)
}

fn write_floors(path: &Path, floors: &BTreeMap<String, f64>) -> Result<(), NodeError> {
    let bytes = serde_json::to_vec(&FloorsFile {
        floors: floors.clone(),
    })
    .map_err(|error| NodeError::new(error.to_string()))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| NodeError::new(error.to_string()))?;
    }
    crate::private_file::replace(path, &bytes).map_err(|error| NodeError::new(error.to_string()))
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
