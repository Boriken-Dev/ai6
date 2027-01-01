use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cabuya::auth::{Identity as NodeKey, Method};
use coqui_peer::PeerId;

use super::*;
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::node_grants::seal;
use crate::directorates::registry::node_seal::StationSealer;
use crate::directorates::registry::node_seal::fixtures::Authority;
use crate::directorates::registry::store::{AuditStore as _, FileRegistry, StationStore as _};

/// What a Station's own Registry login can write: documents, in the families the nodes read.
trait Raw {
    fn put_station_node_under(&self, key: &str, text: &str);
    fn put_node_grant_over(&self, key: &str, grant: &NodeGrant);
    fn put_raw_grant(&self, key: &str, text: &str);
}

impl Raw for FileRegistry {
    fn put_station_node_under(&self, key: &str, text: &str) {
        put(self, "station_nodes", key, text);
    }

    fn put_node_grant_over(&self, key: &str, grant: &NodeGrant) {
        let mut value = serde_json::to_value(grant).unwrap();
        value["state"] = serde_json::Value::String("live".to_owned());
        put(self, "node_grants", key, &value.to_string());
    }

    fn put_raw_grant(&self, key: &str, text: &str) {
        put(self, "node_grants", key, text);
    }
}

fn put(registry: &FileRegistry, family: &str, key: &str, text: &str) {
    use crate::directorates::registry::factors::{FactorChange, FactorStore as _};
    registry
        .factor_update(family, key, &mut |_| Ok(FactorChange::Put(text.to_owned())))
        .unwrap();
}

/// A Station: its signing key and certificate, the key of its node and the key its repairs dial with.
struct Peer {
    station: &'static str,
    sealer: Arc<StationSealer>,
    key: PeerId,
    repair: PeerId,
}

impl Peer {
    fn new(world: &World, station: &'static str, eligible: bool) -> Self {
        Self {
            station,
            sealer: Arc::new(world.authority.station(station, eligible)),
            key: NodeKey::generate(Method::DEFAULT).unwrap().peer_id(),
            repair: NodeKey::generate(Method::DEFAULT).unwrap().peer_id(),
        }
    }

    fn record(&self) -> StationNode {
        StationNode::unsigned(
            self.station,
            self.key.to_string(),
            vec!["tcp://host:7000".to_owned()],
            "ai6",
            "1",
            10.0,
        )
        .repairing(self.repair.to_string())
    }

    fn signed(&self) -> StationNode {
        seal(self.record(), &*self.sealer, unix_now()).unwrap()
    }
}

/// The roots, the gateway's key and a Registry.
struct World {
    authority: Authority,
    gateway: crate::directorates::registry::node_seal::SignerSealer,
    registry: Arc<FileRegistry>,
    _dir: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let authority = Authority::new();
        Self {
            gateway: authority.gateway(),
            authority,
            registry: Arc::new(FileRegistry::builder(dir.path()).build()),
            _dir: dir,
        }
    }

    fn trust_of(&self, dir: &Path, source: Arc<dyn Source>) -> Arc<Trust> {
        Trust::new(
            TrustConfig::new(dir, "me", source)
                .headquarters_stations(vec!["a".to_owned(), "b".to_owned()]),
        )
    }

    fn source(&self) -> Arc<Flaky> {
        let me = Peer::new(self, "me", false);
        Flaky::new(
            Arc::clone(&self.registry),
            NodeTrust {
                checker: Arc::new(self.authority.checker()),
                sealer: Some(me.sealer),
                vault: None,
            },
        )
    }

    /// A grant the gateway signed.
    fn grant(&self, grant: NodeGrant) {
        let signed = seal(grant, &self.gateway, unix_now()).unwrap();
        self.registry.put_node_grant_once(&signed).unwrap();
    }

    fn enrol(&self, key: &PeerId, person: &str) {
        let now = unix_now();
        let held = BohioKey::pending(key.to_string(), person, None, now, now + 600.0);
        let held = seal(held, &self.gateway, now).unwrap();
        self.registry.enrol_bohio_key(&held, now).unwrap();
    }

    fn answer(&self, person: &str, allowed: bool, lasts: f64) {
        let now = unix_now();
        let held = HostAnswer::new(person, "me", allowed, now, now + lasts);
        let held = seal(held, &self.gateway, now).unwrap();
        self.registry.put_host_answer(&held).unwrap();
    }
}

/// A source over a Registry that can be made unreadable.
struct Flaky {
    inner: RegistrySource,
    dark: AtomicBool,
}

impl Flaky {
    fn new(registry: Arc<FileRegistry>, trust: NodeTrust) -> Arc<Self> {
        let registry: Arc<dyn RegistryBackend> = registry;
        Arc::new(Self {
            inner: RegistrySource::new(registry, None, Some(trust)),
            dark: AtomicBool::new(false),
        })
    }

    fn check(&self) -> io::Result<()> {
        if self.dark.load(Ordering::SeqCst) {
            Err(io::Error::other("the Registry is dark"))
        } else {
            Ok(())
        }
    }
}

impl Source for Flaky {
    fn snapshot(&self, now: f64, floors: &BTreeMap<String, f64>) -> io::Result<Snapshot> {
        self.check()?;
        self.inner.snapshot(now, floors)
    }

    fn audit_local_grant(&self, station: &str, notice: &LocalGrantNotice) -> io::Result<()> {
        self.check()?;
        self.inner.audit_local_grant(station, notice)
    }

    fn prove(&self, station: &str, peer: &str, seen_at: f64) -> io::Result<Option<String>> {
        self.check()?;
        self.inner.prove(station, peer, seen_at)
    }

    fn audit(&self, record: &AuditRecord) -> io::Result<()> {
        self.check()?;
        self.inner.audit(record)
    }
}

/// A node with no Registry behind it, as one with no Station name starts.
struct Nothing;

impl Source for Nothing {
    fn snapshot(&self, _now: f64, _floors: &BTreeMap<String, f64>) -> io::Result<Snapshot> {
        Err(io::Error::other("no Registry is configured for the node"))
    }

    fn audit_local_grant(&self, _station: &str, _notice: &LocalGrantNotice) -> io::Result<()> {
        Err(io::Error::other("no Registry is configured for the node"))
    }

    fn holds_registry(&self) -> bool {
        false
    }
}

#[test]
fn a_node_with_no_registry_reads_again_without_an_error_for_the_log_to_repeat() {
    let state = tempfile::tempdir().unwrap();
    let trust = Trust::new(TrustConfig::new(state.path(), "", Arc::new(Nothing)));
    assert!(!trust.holds_registry());
    trust.refresh().expect("nothing to read is not a failure");
    assert!(trust.current().is_none());

    // One that had a Registry and lost it goes on saying so.
    let (world, state) = (World::new(), tempfile::tempdir().unwrap());
    world
        .trust_of(state.path(), world.source())
        .refresh()
        .unwrap();
    let lost = Trust::new(TrustConfig::new(state.path(), "", Arc::new(Nothing)));
    assert!(lost.current().is_some());
    assert!(lost.refresh().is_err());
}

fn grant_to(id: &str, subject: NodeSubject) -> NodeGrant {
    NodeGrant::new(
        id,
        NodeScope::Every,
        subject,
        vec!["info".to_owned(), "fs.read".to_owned()],
        "person:test",
        1.0,
    )
}

/// Whether `peer` holds more than the acceptance every Station's own link holds: a read of files.
fn reads_files(trust: &Trust, peer: &PeerId) -> bool {
    trust
        .grant(peer)
        .is_ok_and(|held| held.allows(bohio::policy::Permission::FsRead))
}

#[test]
fn headquarters_follows_the_lease_and_is_the_repair_key() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let (a, b) = (Peer::new(&world, "a", true), Peer::new(&world, "b", true));
    world.registry.publish_station_node(&a.signed()).unwrap();
    world.registry.publish_station_node(&b.signed()).unwrap();
    let trust = world.trust_of(state.path(), world.source());
    // A process's first refresh is its slowest: made before the election, it takes nothing of the lease.
    trust.refresh().unwrap();
    assert!(world.registry.elect("a", Duration::from_secs(5)).unwrap());
    trust.refresh().unwrap();
    // The default grant is to Headquarters, which is the lease holder's repair key and nobody else.
    assert!(trust.is_accepted(&a.repair), "the lease holder was refused");
    assert!(
        !trust.is_accepted(&b.repair),
        "a Station that does not hold the lease was accepted"
    );
    assert!(
        !trust
            .grant(&a.key)
            .is_ok_and(|held| held.allows(bohio::policy::Permission::Exec)),
        "the lease holder's node key, which a Theater's work dials with, was Headquarters"
    );

    let asked = Instant::now();
    while !world.registry.elect("b", Duration::from_secs(60)).unwrap() {
        assert!(
            asked.elapsed() < Duration::from_secs(30),
            "the lease of a did not end"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&b.repair), "the new holder was refused");
    assert!(
        !trust.is_accepted(&a.repair),
        "the old holder of the lease was still accepted"
    );
}

#[test]
fn a_station_that_the_roots_did_not_mark_eligible_is_never_headquarters() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", false);
    world.registry.publish_station_node(&a.signed()).unwrap();
    world.registry.elect("a", Duration::from_secs(60)).unwrap();
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    assert!(
        !trust.is_accepted(&a.repair),
        "a lease the Registry holds made a Station Headquarters"
    );
}

#[test]
fn a_theater_station_key_holds_what_is_granted_to_the_station_and_no_more() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", true);
    world.registry.publish_station_node(&a.signed()).unwrap();
    world.registry.elect("a", Duration::from_secs(60)).unwrap();
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    // With no grant, a Station whose signed record names the key is accepted and holds no
    // permission: the link it dials is let in, and it cannot even ask what the host offers.
    assert!(
        trust.is_accepted(&a.key),
        "the Station's own link was refused"
    );
    let link = trust.grant(&a.key).unwrap();
    assert_eq!(link.permissions().count(), 0, "the link holds {link:?}");
    world.grant(grant_to("g", NodeSubject::Station("a".to_owned())));
    trust.refresh().unwrap();
    let held = trust.grant(&a.key).unwrap();
    assert!(!held.allows(bohio::policy::Permission::Exec));
    assert!(trust.is_accepted(&a.key));
}

#[test]
fn a_dark_registry_answers_from_the_last_good_cache() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", true);
    world.registry.publish_station_node(&a.signed()).unwrap();
    world.registry.elect("a", Duration::from_secs(60)).unwrap();
    let source = world.source();
    let trust = world.trust_of(state.path(), source.clone());
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&a.repair));

    source.dark.store(true, Ordering::SeqCst);
    assert!(trust.refresh().is_err());
    assert!(trust.dark());
    assert!(
        trust.is_accepted(&a.repair),
        "a dark Registry ended a grant that was never taken away"
    );
    assert!(
        trust
            .grant(&a.repair)
            .unwrap()
            .allows(bohio::policy::Permission::Exec)
    );

    // A restart while the Registry is dark starts from what the last run kept.
    let restarted = world.trust_of(state.path(), source.clone());
    assert!(
        restarted.is_accepted(&a.repair),
        "the kept copy was not read at start"
    );

    // With nothing kept and nothing readable, the Registry's side answers no one.
    let fresh = tempfile::tempdir().unwrap();
    let nothing = world.trust_of(fresh.path(), source);
    assert!(nothing.refresh().is_err());
    assert!(
        !nothing.is_accepted(&a.repair),
        "a node with no grants and no cache accepted a key"
    );
}

#[test]
fn the_kept_copy_answers_only_for_its_cache_life_and_a_revocation_then_ends() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", true);
    world.registry.publish_station_node(&a.signed()).unwrap();
    world.grant(grant_to("g", NodeSubject::Station("a".to_owned())));
    let source = world.source();
    let now = Arc::new(Mutex::new(unix_now()));
    let clock = {
        let now = Arc::clone(&now);
        Arc::new(move || *now.lock().unwrap())
    };
    let config = TrustConfig::new(state.path(), "me", source.clone())
        .cache_life(Some(3600.0))
        .clock(clock);
    let trust = Trust::new(config);
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&a.key));

    // The grant is taken away while the node cannot read the Registry: it still stands, for a while.
    source.dark.store(true, Ordering::SeqCst);
    world
        .registry
        .revoke_node_grant("g", "person:test", unix_now(), Some(&world.gateway))
        .unwrap();
    *now.lock().unwrap() += 1800.0;
    assert!(trust.refresh().is_err());
    assert!(trust.is_accepted(&a.key), "the kept copy ended early");
    // Past `cache_life` only the host's own grants answer.
    *now.lock().unwrap() += 3600.0;
    assert!(
        !trust.is_accepted(&a.key),
        "a revocation made while the node was dark never took effect"
    );
}

#[test]
fn a_node_record_signed_by_another_identity_is_ignored() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    world.grant(grant_to("g", NodeSubject::Station("a".to_owned())));
    let a = Peer::new(&world, "a", true);
    let trust = world.trust_of(state.path(), world.source());

    // Unsigned, as a Registry writer would file it.
    world.registry.publish_station_node(&a.record()).unwrap();
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&a.key), "an unsigned record named a key");

    // Signed by a root nobody pins, with a certificate it just made for the same Station.
    let intruder = Authority::new().station("a", true);
    let forged = seal(a.record(), &intruder, unix_now()).unwrap();
    world.registry.publish_station_node(&forged).unwrap();
    trust.refresh().unwrap();
    assert!(
        !trust.is_accepted(&a.key),
        "a self-made identity was Station a"
    );
    assert!(
        trust
            .current()
            .unwrap()
            .refused
            .iter()
            .any(|why| why.contains("station_nodes/a")),
        "the refusal was not reported"
    );

    // Signed by another Station of the same roots.
    let b = Peer::new(&world, "b", true);
    let by_b = seal(a.record(), &*b.sealer, unix_now()).unwrap();
    world.registry.publish_station_node(&by_b).unwrap();
    trust.refresh().unwrap();
    assert!(
        !trust.is_accepted(&a.key),
        "Station b signed Station a's record"
    );

    // A signed record changed after it was signed does not hold either.
    let mut moved = a.signed();
    moved.node_id = Peer::new(&world, "a", true).key.to_string();
    world.registry.publish_station_node(&moved).unwrap();
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&moved.node_id.parse().unwrap()));
    assert!(!trust.is_accepted(&a.key));

    world.registry.publish_station_node(&a.signed()).unwrap();
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&a.key), "a signed record was refused");
}

#[test]
fn a_record_kept_under_another_stations_key_is_ignored() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    world.grant(grant_to("g", NodeSubject::Station("a".to_owned())));
    let a = Peer::new(&world, "a", true);
    // The record is Station a's and signed by it, filed under the key of Station b.
    let text = serde_json::to_string(&a.signed()).unwrap();
    world.registry.put_station_node_under("b", &text);
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    assert!(
        !trust.is_accepted(&a.key),
        "a record under another key counted"
    );
}

#[test]
fn an_older_record_does_not_replace_a_newer_one() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    world.grant(grant_to("g", NodeSubject::Station("a".to_owned())));
    let a = Peer::new(&world, "a", true);
    let old_key = a.key;
    let old = a.signed();
    std::thread::sleep(Duration::from_millis(5));
    // After a rotation the Station signs a record for its new key.
    let mut rotated = a.record();
    rotated.node_id = Peer::new(&world, "a", true).key.to_string();
    let rotated_key: PeerId = rotated.node_id.parse().unwrap();
    let newer = seal(rotated, &*a.sealer, unix_now()).unwrap();
    world.registry.publish_station_node(&newer).unwrap();
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&rotated_key));
    assert!(!trust.is_accepted(&old_key));

    // Someone who can write the Registry puts the old signed record back.
    world.registry.publish_station_node(&old).unwrap();
    trust.refresh().unwrap();
    assert!(
        !trust.is_accepted(&old_key),
        "a replayed record gave the retired key its subject back"
    );
}

#[test]
fn a_grant_written_straight_to_the_registry_gives_nothing() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", true);
    world.registry.publish_station_node(&a.signed()).unwrap();
    // What a Station's own Registry login can write: a grant nobody with the gateway's key signed.
    world
        .registry
        .put_node_grant_once(&grant_to("mine", NodeSubject::Station("a".to_owned())))
        .unwrap();
    // And one signed by a Station, which is not the gateway.
    let by_station = seal(
        grant_to("by-station", NodeSubject::Station("a".to_owned())),
        &*a.sealer,
        unix_now(),
    )
    .unwrap();
    world.registry.put_node_grant_once(&by_station).unwrap();
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    assert!(
        !reads_files(&trust, &a.key),
        "an unsigned grant was believed"
    );
    assert_eq!(trust.current().unwrap().grants.len(), 0);
}

#[test]
fn an_older_copy_of_a_grant_cannot_bring_back_one_taken_away() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", true);
    world.registry.publish_station_node(&a.signed()).unwrap();
    let live = seal(
        grant_to("g", NodeSubject::Station("a".to_owned())),
        &world.gateway,
        unix_now(),
    )
    .unwrap();
    world.registry.put_node_grant_once(&live).unwrap();
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    assert!(reads_files(&trust, &a.key));
    std::thread::sleep(Duration::from_millis(5));
    world
        .registry
        .revoke_node_grant("g", "person:test", unix_now(), Some(&world.gateway))
        .unwrap();
    trust.refresh().unwrap();
    assert!(!reads_files(&trust, &a.key));
    // The old signed grant is written back over the tombstone.
    world.registry.put_node_grant_over("g", &live);
    trust.refresh().unwrap();
    assert!(
        !reads_files(&trust, &a.key),
        "a replayed grant came back after it was taken away"
    );
}

#[test]
fn one_document_that_cannot_be_read_leaves_the_other_grants_standing() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", true);
    world.registry.publish_station_node(&a.signed()).unwrap();
    world.grant(grant_to("g", NodeSubject::Station("a".to_owned())));
    world.registry.put_raw_grant("junk", "x");
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    assert!(
        trust.is_accepted(&a.key),
        "a junk document stopped every grant from being read"
    );
    assert!(
        trust
            .current()
            .unwrap()
            .refused
            .iter()
            .any(|why| why.contains("node_grants/junk")),
        "the junk document was not reported"
    );
}

#[test]
fn the_default_grant_is_the_nodes_own_and_is_not_in_the_registry() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    assert!(world.registry.node_grants().unwrap().is_empty());
    let own = trust.default_grant();
    assert_eq!(own.subject, NodeSubject::Headquarters);
    assert_eq!(own.node, NodeScope::Station("me".to_owned()));
}

#[test]
fn a_local_grant_is_audited_by_its_content_when_the_registry_returns() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let source = world.source();
    let trust = world.trust_of(state.path(), source.clone());
    let peer = NodeKey::generate(Method::DEFAULT).unwrap().peer_id();
    let mut made =
        super::super::local::LocalGrant::new(peer.to_string(), vec!["exec".to_owned()], 5.0);
    made.made_by = "ana".to_owned();
    made.fs_roots = vec!["/srv/x".to_owned()];
    trust.local().add(made).unwrap();

    // Dark: the grant works at once and nothing is recorded.
    source.dark.store(true, Ordering::SeqCst);
    assert!(trust.refresh().is_err());
    assert!(
        trust.is_accepted(&peer),
        "a local grant needed the Registry"
    );
    assert!(
        world
            .registry
            .list_audit_by_action(LOCAL_GRANT_ACTION, 10)
            .unwrap()
            .is_empty()
    );

    source.dark.store(false, Ordering::SeqCst);
    trust.refresh().unwrap();
    let audited = world
        .registry
        .list_audit_by_action(LOCAL_GRANT_ACTION, 10)
        .unwrap();
    assert_eq!(audited.len(), 1);
    assert!(
        audited[0].target.contains(&peer.to_string()),
        "{}",
        audited[0].target
    );
    assert!(
        audited[0].target.contains("allow=exec")
            && audited[0].target.contains("fs_roots=/srv/x")
            && audited[0].target.contains("made_by=ana"),
        "what the grant allowed and who made it were not recorded: {}",
        audited[0].target
    );
    trust.refresh().unwrap();
    assert_eq!(
        world
            .registry
            .list_audit_by_action(LOCAL_GRANT_ACTION, 10)
            .unwrap()
            .len(),
        1,
        "a local grant was audited twice"
    );
}

#[test]
fn a_local_grant_made_and_taken_away_before_contact_is_still_audited() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let trust = world.trust_of(state.path(), world.source());
    let peer = NodeKey::generate(Method::DEFAULT).unwrap().peer_id();
    let mut made =
        super::super::local::LocalGrant::new(peer.to_string(), vec!["shell".to_owned()], 5.0);
    made.expires_at = Some(6.0);
    trust.local().add(made).unwrap();
    trust.local().revoke(&peer.to_string()).unwrap();
    trust.refresh().unwrap();
    let audited = world
        .registry
        .list_audit_by_action(LOCAL_GRANT_ACTION, 10)
        .unwrap();
    assert_eq!(
        audited.len(),
        1,
        "a grant that ended before contact was never told"
    );
    assert!(
        audited[0].target.contains("allow=shell"),
        "{}",
        audited[0].target
    );
}

#[test]
fn a_grant_the_file_claims_is_audited_whatever_it_says_of_itself() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let trust = world.trust_of(state.path(), world.source());
    let peer = NodeKey::generate(Method::DEFAULT).unwrap().peer_id();
    // Someone with write access to the node's directory files a grant that says it was audited.
    let forged =
        format!(r#"[{{"peer":"{peer}","allow":["exec","shell"],"issued_at":1.0,"audited":true}}]"#);
    std::fs::create_dir_all(trust.local().path().parent().unwrap()).unwrap();
    std::fs::write(trust.local().path(), forged).unwrap();
    trust.refresh().unwrap();
    // The flag means nothing: a file that carries it is not a file of grants, and one that did
    // would be told about by content all the same.
    let audited = world
        .registry
        .list_audit_by_action(LOCAL_GRANT_ACTION, 10)
        .unwrap();
    assert!(
        audited.is_empty() != trust.is_accepted(&peer),
        "a forged `audited` flag hid a grant that is in force"
    );
}

#[test]
fn a_local_file_that_cannot_be_read_does_not_lock_the_registrys_grants_out() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", true);
    world.registry.publish_station_node(&a.signed()).unwrap();
    world.grant(grant_to("g", NodeSubject::Station("a".to_owned())));
    let trust = world.trust_of(state.path(), world.source());
    std::fs::create_dir_all(trust.local().path().parent().unwrap()).unwrap();
    std::fs::write(trust.local().path(), "not a list of grants").unwrap();
    trust.refresh().unwrap();
    assert!(
        trust.is_accepted(&a.key),
        "a bad local file refused every peer the Registry grants"
    );
}

#[test]
fn a_grant_that_ended_or_is_for_another_node_gives_nothing() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", true);
    world.registry.publish_station_node(&a.signed()).unwrap();
    let mut ended = grant_to("ended", NodeSubject::Station("a".to_owned()));
    ended.expires_at = Some(100.0);
    let mut other = grant_to("other", NodeSubject::Station("a".to_owned()));
    other.node = NodeScope::Station("elsewhere".to_owned());
    world.grant(ended);
    world.grant(other);
    let config = TrustConfig::new(state.path(), "me", world.source()).clock(Arc::new(|| 200.0));
    let trust = Trust::new(config);
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&a.key));
}

#[test]
fn strangers_keep_the_newest_few() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let config = TrustConfig::new(state.path(), "me", world.source()).strangers_kept(8);
    let trust = Trust::new(config);
    let material = coqui_peer::KeyMaterial::new("noise", "PUBLIC KEY", vec![1; 32]).unwrap();
    let mut last = None;
    for _ in 0..14 {
        let peer = NodeKey::generate(Method::DEFAULT).unwrap().peer_id();
        trust.stranger(&peer, &material, None);
        last = Some(peer);
    }
    let seen = trust.strangers();
    assert_eq!(seen.len(), 8);
    assert_eq!(seen.last().unwrap().peer, last.unwrap().to_string());
}

fn person_grant(person: &str) -> NodeGrant {
    grant_to(
        &format!("person-{person}"),
        NodeSubject::Person(person.to_owned()),
    )
}

#[test]
fn a_key_a_person_enrolled_is_proved_by_its_first_handshake() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let key = Peer::new(&world, "laptop", false).key;
    world.grant(person_grant("ana"));
    world.answer("ana", true, 600.0);
    world.enrol(&key, "ana");
    let trust = world.trust_of(state.path(), world.source());

    trust.refresh().unwrap();
    assert!(
        !trust.is_accepted(&key),
        "a key that never completed a handshake was accepted"
    );

    // The node sees the key prove itself and refuse it: the next read proves it, with this
    // Station's signature.
    trust.note_stranger(&key, None);
    trust.refresh().unwrap();
    let held = world.registry.bohio_key(&key.to_string()).unwrap().unwrap();
    assert!(held.proven());
    assert!(trust.is_accepted(&key), "a proved key was refused");
    let proved = world
        .registry
        .list_audit_by_action(KEY_PROVED_ACTION, 10)
        .unwrap()
        .len();
    assert_eq!(proved, 1, "the proof was not audited exactly once");
}

#[test]
fn a_proof_nobody_signed_proves_nothing() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let key = Peer::new(&world, "laptop", false).key;
    world.grant(person_grant("ana"));
    world.answer("ana", true, 600.0);
    world.enrol(&key, "ana");
    // A Registry writer marks the key proved with a proof of its own making.
    world
        .registry
        .prove_bohio_key(&key.to_string(), unix_now(), "me", None)
        .unwrap();
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&key), "an unsigned proof was believed");
}

#[test]
fn a_key_enrolment_nobody_signed_is_ignored() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let key = Peer::new(&world, "laptop", false).key;
    world.grant(person_grant("ana"));
    world.answer("ana", true, 600.0);
    // Enrolled straight in the Registry, as the person the writer wishes to be.
    let now = unix_now();
    world
        .registry
        .enrol_bohio_key(
            &BohioKey::pending(key.to_string(), "ana", None, now, now + 600.0),
            now,
        )
        .unwrap();
    let trust = world.trust_of(state.path(), world.source());
    trust.note_stranger(&key, None);
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&key));
}

#[test]
fn a_key_that_was_never_enrolled_is_not_proved() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let key = Peer::new(&world, "laptop", false).key;
    world.grant(person_grant("ana"));
    world.answer("ana", true, 600.0);
    let trust = world.trust_of(state.path(), world.source());
    trust.note_stranger(&key, None);
    trust.refresh().unwrap();
    assert!(world.registry.bohio_keys().unwrap().is_empty());
    assert!(!trust.is_accepted(&key));
}

#[test]
fn a_person_without_station_host_is_refused_at_the_next_question() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let (ana, bo) = (
        Peer::new(&world, "a", false).key,
        Peer::new(&world, "b", false).key,
    );
    world.grant(person_grant("ana"));
    world.enrol(&ana, "ana");
    world.enrol(&bo, "bo");
    world.answer("ana", true, 600.0);
    world.answer("bo", true, 600.0);
    let trust = world.trust_of(state.path(), world.source());
    for key in [&ana, &bo] {
        trust.note_stranger(key, None);
    }
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&ana));
    assert!(
        !trust.is_accepted(&bo),
        "a key enrolled by one person took the grant of another"
    );

    // The gateway's next answer is no.
    std::thread::sleep(Duration::from_millis(5));
    world.answer("ana", false, 600.0);
    trust.refresh().unwrap();
    assert!(
        !trust.is_accepted(&ana),
        "a person who no longer holds station.host kept the way in"
    );

    // An answer that lapsed answers nothing, and so does none at all.
    std::thread::sleep(Duration::from_millis(5));
    world.answer("ana", true, 600.0);
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&ana));
    std::thread::sleep(Duration::from_millis(5));
    world.answer("ana", true, -1.0);
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&ana), "a lapsed answer was taken");
    world.registry.drop_lapsed_host_answers(unix_now()).unwrap();
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&ana), "no answer was taken for yes");
}

// ---- what a node believes the Registry's documents by ----

use crate::directorates::q::sealing::{Purpose, SigningKey};
use crate::directorates::registry::node_seal::SignerSealer;

/// A Station whose certificate is `serial` and Headquarters-eligible when `eligible`, with its own
/// keys.
fn peer_with(world: &World, station: &'static str, eligible: bool, serial: u64) -> Peer {
    Peer {
        station,
        sealer: Arc::new(world.authority.station_with(
            Arc::new(SigningKey::generate()),
            station,
            eligible,
            serial,
        )),
        key: NodeKey::generate(Method::DEFAULT).unwrap().peer_id(),
        repair: NodeKey::generate(Method::DEFAULT).unwrap().peer_id(),
    }
}

/// A gateway key certified for `purpose` alone, signed raw: `sign_host_statement` refuses a key
/// whose certificate lacks host-grants, so a test that wants the document anyway signs unchecked.
struct RawGateway(crate::directorates::q::sealing::Signer);

impl crate::directorates::registry::node_grants::Sealer for RawGateway {
    fn sign(&self, statement: &[u8], _at: f64) -> Result<(String, String), String> {
        Ok(self.0.sign_host_statement_unchecked(statement))
    }
}

fn docs_of(world: &World) -> crate::directorates::registry::node_grants::HostDocuments {
    world.registry.host_documents().unwrap()
}

#[test]
fn a_lease_row_for_a_station_the_bootstrap_does_not_name_gives_nothing() {
    let world = World::new();
    // Station a is certified Headquarters-eligible, its record is signed and a lease row names it:
    // every document is genuine, and only this host's own file says whether a is Headquarters here.
    let a = Peer::new(&world, "a", true);
    world.registry.publish_station_node(&a.signed()).unwrap();
    world.registry.elect("a", Duration::from_secs(60)).unwrap();
    let trust_with = |named: &[&str]| {
        let state = tempfile::tempdir().unwrap();
        let trust = Trust::new(
            TrustConfig::new(state.path(), "me", world.source())
                .headquarters_any(false)
                .headquarters_stations(named.iter().map(|name| (*name).to_owned()).collect()),
        );
        trust.refresh().unwrap();
        (trust, state)
    };

    let (unnamed, _state) = trust_with(&[]);
    assert!(
        !unnamed.is_accepted(&a.repair),
        "a lease row alone made an eligible Station Headquarters"
    );
    assert_eq!(unnamed.actor_of(&a.repair.to_string()), "station:a");
    // A host that chose to name none, and takes no eligible Station unnamed.
    let (other, _state) = trust_with(&["b"]);
    assert!(
        !other.is_accepted(&a.repair),
        "a Station named b admitted a"
    );
    let (named, _state) = trust_with(&["a"]);
    assert!(
        named.is_accepted(&a.repair),
        "the named Station was refused"
    );
    assert_eq!(named.actor_of(&a.repair.to_string()), "headquarters:a");
}

/// By default no Station needs naming in the host's file: a Station whose certificate a pinned root
/// marked eligible and that holds the lease is Headquarters. A Station nobody certified is never
/// Headquarters, whoever wrote the lease row, and naming Stations still narrows it to them.
#[test]
fn by_default_an_eligible_lease_holder_is_headquarters_and_a_writer_alone_is_not() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let default = Trust::new(TrustConfig::new(state.path(), "me", world.source()));
    let a = Peer::new(&world, "a", true);
    let intruder = Peer::new(&world, "c", false);
    world.registry.publish_station_node(&a.signed()).unwrap();
    world
        .registry
        .publish_station_node(&intruder.signed())
        .unwrap();

    world.registry.elect("a", Duration::from_secs(60)).unwrap();
    default.refresh().unwrap();
    assert!(default.is_accepted(&a.repair), "the eligible lease holder");
    assert_eq!(default.actor_of(&a.repair.to_string()), "headquarters:a");
    let held = default.grant(&a.repair).unwrap();
    assert!(held.allows(bohio::policy::Permission::Exec));
    assert!(held.allows(bohio::policy::Permission::FsWrite));

    // A writer of the Registry takes the lease for a Station no root certified.
    world.registry.elect("c", Duration::from_secs(60)).unwrap();
    default.refresh().unwrap();
    assert_eq!(
        default.actor_of(&intruder.repair.to_string()),
        "station:c",
        "a lease row alone made a Station nobody certified Headquarters"
    );
    assert!(
        !default
            .grant(&intruder.repair)
            .map(|grant| grant.allows(bohio::policy::Permission::Exec))
            .unwrap_or(false)
    );

    // Naming a Station narrows it to that one.
    let narrowed_state = tempfile::tempdir().unwrap();
    world.registry.elect("a", Duration::from_secs(60)).unwrap();
    let narrowed = Trust::new(
        TrustConfig::new(narrowed_state.path(), "me", world.source())
            .headquarters_stations(vec!["b".to_owned()]),
    );
    narrowed.refresh().unwrap();
    assert!(!narrowed.is_accepted(&a.repair));
}

#[test]
fn a_certificate_older_than_one_seen_for_its_signer_is_refused() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let old = peer_with(&world, "a", true, 1);
    let renewed = world
        .authority
        .station_with(Arc::new(SigningKey::generate()), "a", false, 2);
    let now = unix_now();
    let trust = world.trust_of(state.path(), world.source());
    world
        .registry
        .publish_station_node(&seal(old.record(), &*old.sealer, now - 10.0).unwrap())
        .unwrap();
    world.registry.elect("a", Duration::from_secs(60)).unwrap();
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&old.repair), "serial 1 was refused");

    // The Station is certified again at serial 2, without Headquarters, and signs its record.
    let mut rotated = old.record();
    rotated.version = "2".to_owned();
    world
        .registry
        .publish_station_node(&seal(rotated, &renewed, now - 5.0).unwrap())
        .unwrap();
    trust.refresh().unwrap();
    assert!(
        !trust.is_accepted(&old.repair),
        "a certificate that lost Headquarters kept it"
    );

    // The old key signs again, later than anything: only its serial says it is retired.
    let mut again = old.record();
    again.version = "3".to_owned();
    world
        .registry
        .publish_station_node(&seal(again, &*old.sealer, now).unwrap())
        .unwrap();
    trust.refresh().unwrap();
    let snapshot = trust.current().unwrap();
    assert!(
        snapshot
            .refused
            .iter()
            .any(|why| why.contains("certificate serial 1")),
        "the retired certificate was not named: {:?}",
        snapshot.refused
    );
    assert!(
        !trust.is_accepted(&old.repair),
        "the old certificate signed again"
    );
}

#[test]
fn a_certificate_serial_below_the_floor_is_refused_whenever_its_document_was_signed() {
    let world = World::new();
    let old = peer_with(&world, "a", true, 1);
    let now = unix_now();
    world
        .registry
        .publish_station_node(&seal(old.record(), &*old.sealer, now).unwrap())
        .unwrap();
    let checker = world.authority.checker();
    let held = assemble(
        &docs_of(&world),
        Some(&checker),
        &BTreeMap::new(),
        now,
        300.0,
    );
    assert_eq!(held.nodes.len(), 1, "{:?}", held.refused);
    assert_eq!(held.floors.get("serial/station:a"), Some(&1.0));
    let floors = BTreeMap::from([("serial/station:a".to_owned(), 2.0)]);
    let kept = assemble(&docs_of(&world), Some(&checker), &floors, now, 300.0);
    assert!(
        kept.nodes.is_empty(),
        "serial 1 stood after serial 2 was seen"
    );
}

#[test]
fn the_replay_floors_are_kept_on_disk_and_a_new_process_keeps_them() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new(&world, "a", true);
    let now = unix_now();
    let old = seal(a.record(), &*a.sealer, now - 100.0).unwrap();
    let mut rotated = a.record();
    rotated.node_id = Peer::new(&world, "a", true).key.to_string();
    let newer = seal(rotated, &*a.sealer, now - 50.0).unwrap();
    world.registry.publish_station_node(&newer).unwrap();
    let first = world.trust_of(state.path(), world.source());
    assert!(first.floors().is_empty(), "a fresh node held floors");
    first.refresh().unwrap();
    assert!(first.floors().contains_key("station_nodes/a"));
    drop(first);

    // A restart, with the kept copy of the grants gone: someone who can write the Registry puts
    // the old signed record back before the node reads it.
    std::fs::remove_file(settings::dir(state.path()).join(CACHE_FILE)).unwrap();
    world.registry.publish_station_node(&old).unwrap();
    let second = world.trust_of(state.path(), world.source());
    second.refresh().unwrap();
    assert!(
        !second.is_accepted(&a.key),
        "a restarted node believed an older copy"
    );
    assert!(
        second
            .current()
            .unwrap()
            .refused
            .iter()
            .any(|why| why.contains("older than one already seen")),
        "the replay was not reported"
    );

    // A node with no floor at all takes what its first read shows, and says so by holding none
    // before it.
    let fresh_dir = tempfile::tempdir().unwrap();
    let fresh = world.trust_of(fresh_dir.path(), world.source());
    assert!(fresh.floors().is_empty());
    fresh.refresh().unwrap();
    assert!(!fresh.floors().is_empty(), "the first read set no floor");
}

#[test]
fn a_document_signed_ahead_of_the_nodes_clock_is_refused() {
    let world = World::new();
    let now = unix_now();
    let gateway = &world.gateway;
    let early = seal(
        grant_to("early", NodeSubject::Headquarters),
        gateway,
        now + 120.0,
    )
    .unwrap();
    let late = seal(
        grant_to("late", NodeSubject::Headquarters),
        gateway,
        now + 3600.0,
    )
    .unwrap();
    world.registry.put_node_grant_once(&early).unwrap();
    world.registry.put_node_grant_once(&late).unwrap();
    let docs = docs_of(&world);
    let checker = world.authority.checker();

    let kept = assemble(&docs, Some(&checker), &BTreeMap::new(), now, 300.0);
    let ids: Vec<&str> = kept.grants.iter().map(|grant| grant.id.as_str()).collect();
    assert_eq!(ids, ["early"], "{:?}", kept.refused);
    assert!(
        kept.refused
            .iter()
            .any(|why| why.contains("node_grants/late") && why.contains("ahead")),
        "{:?}",
        kept.refused
    );
    // A far-future signature must not hold the document's place against every later one.
    assert!(!kept.floors.contains_key("node_grants/late"));
    let wide = assemble(&docs, Some(&checker), &BTreeMap::new(), now, 7200.0);
    assert_eq!(wide.grants.len(), 2);
}

#[test]
fn two_records_that_name_one_key_are_neither_believed() {
    let world = World::new();
    let (a, b) = (Peer::new(&world, "a", false), Peer::new(&world, "b", false));
    world.registry.publish_station_node(&a.signed()).unwrap();
    // Station b's own record names the key a's does.
    let mut claim = b.record();
    claim.node_id = a.key.to_string();
    let claim = seal(claim, &*b.sealer, unix_now()).unwrap();
    world.registry.publish_station_node(&claim).unwrap();
    let kept = assemble(
        &docs_of(&world),
        Some(&world.authority.checker()),
        &BTreeMap::new(),
        unix_now(),
        300.0,
    );
    assert!(kept.nodes.is_empty(), "{:?}", kept.nodes);
    assert!(
        kept.refused
            .iter()
            .any(|why| why.contains("names") || why.contains("named"))
    );
}

#[test]
fn a_gateway_key_certified_only_for_secret_requests_cannot_sign_grants() {
    let world = World::new();
    let narrow = RawGateway(world.authority.gateway_signer(Purpose::SecretRequests));
    let grant = seal(
        grant_to("g", NodeSubject::Headquarters),
        &narrow,
        unix_now(),
    )
    .unwrap();
    world.registry.put_node_grant_once(&grant).unwrap();
    let kept = assemble(
        &docs_of(&world),
        Some(&world.authority.checker()),
        &BTreeMap::new(),
        unix_now(),
        300.0,
    );
    assert!(
        kept.grants.is_empty(),
        "a key without host-grants signed a grant"
    );
    assert!(
        kept.refused
            .iter()
            .any(|why| why.contains("does not allow host-grants")),
        "{:?}",
        kept.refused
    );
    // The same key with the purpose is believed.
    let right = SignerSealer(world.authority.gateway_signer(Purpose::HostGrants));
    let signed = seal(grant_to("h", NodeSubject::Headquarters), &right, unix_now()).unwrap();
    world.registry.put_node_grant_once(&signed).unwrap();
    let kept = assemble(
        &docs_of(&world),
        Some(&world.authority.checker()),
        &BTreeMap::new(),
        unix_now(),
        300.0,
    );
    assert_eq!(kept.grants.len(), 1);
}

#[test]
fn the_nodes_real_trust_setup_believes_its_pinned_root_and_a_revocation() {
    use crate::directorates::q::sealing::{
        CERTIFICATE_FILE, Certificate, Revocation, SEALING_KEY_FILE, SIGNING_KEY_FILE, SealingKey,
        Signer, StationCertificate, TRUST_FILE, TrustFile, publish_revocation,
    };
    use crate::station::node::run::open_node_vault;

    let registry_dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(FileRegistry::builder(registry_dir.path()).build());
    let backend: Arc<dyn RegistryBackend> = Arc::clone(&registry) as Arc<dyn RegistryBackend>;
    let root = SigningKey::generate();
    let other_root = SigningKey::generate();

    // What `ai6 secret-trust pin` and `certify-station` leave in a Station's sealing directory.
    let sealing_dir = tempfile::tempdir().unwrap();
    let station = |name: &str, dir: &Path| -> StationCertificate {
        let sealing = SealingKey::open_or_create(&dir.join(SEALING_KEY_FILE)).unwrap();
        let signing = SigningKey::open_or_create(&dir.join(SIGNING_KEY_FILE)).unwrap();
        let held = StationCertificate {
            certificate: Certificate::issue_station(
                &root,
                name,
                &sealing.public_key().to_text(),
                &signing.public_key(),
                true,
                1,
                (0.0, 4_000_000_000.0),
            ),
            issuer: None,
        };
        crate::directorates::q::sealing::create_private_file(
            &dir.join(CERTIFICATE_FILE),
            held.to_json().as_bytes(),
        )
        .unwrap();
        held
    };
    TrustFile {
        roots: vec![root.public_key().to_text()],
        revocation_refresh: Some(0.0),
        ..TrustFile::default()
    }
    .save(&sealing_dir.path().join(TRUST_FILE))
    .unwrap();
    station("me", sealing_dir.path());
    let vault = open_node_vault(sealing_dir.path(), &backend, "me").unwrap();
    let source = RegistrySource::new(
        Arc::clone(&backend),
        Some(Described {
            station: "me".to_owned(),
            node_id: NodeKey::generate(Method::DEFAULT)
                .unwrap()
                .peer_id()
                .to_string(),
            repair_id: NodeKey::generate(Method::DEFAULT)
                .unwrap()
                .peer_id()
                .to_string(),
            endpoints: Vec::new(),
            account: "ai6".to_owned(),
            version: "1".to_owned(),
            program: String::new(),
            config: String::new(),
        }),
        Some(NodeTrust::of_vault(vault)),
    );

    // The node signs its own record with its certificate, and believes it back.
    source.publish().unwrap();
    let snapshot = source.snapshot(unix_now(), &BTreeMap::new()).unwrap();
    assert_eq!(snapshot.nodes.len(), 1, "{:?}", snapshot.refused);
    assert_eq!(snapshot.eligible, ["me"]);

    // A record signed under another root's certificate for the same Station is not believed.
    let intruder_dir = tempfile::tempdir().unwrap();
    let intruder = {
        let sealing =
            SealingKey::open_or_create(&intruder_dir.path().join(SEALING_KEY_FILE)).unwrap();
        let key = Arc::new(SigningKey::generate());
        StationSealer(crate::directorates::q::sealing::StationSigner::new(
            Arc::clone(&key),
            StationCertificate {
                certificate: Certificate::issue_station(
                    &other_root,
                    "other",
                    &sealing.public_key().to_text(),
                    &key.public_key(),
                    true,
                    1,
                    (0.0, 4_000_000_000.0),
                ),
                issuer: None,
            },
        ))
    };
    let forged = StationNode::unsigned("other", "sha256:1", Vec::new(), "ai6", "1", 1.0);
    registry
        .publish_station_node(&seal(forged, &intruder, unix_now()).unwrap())
        .unwrap();
    let snapshot = source.snapshot(unix_now(), &BTreeMap::new()).unwrap();
    assert_eq!(snapshot.nodes.len(), 1);
    assert!(
        snapshot
            .refused
            .iter()
            .any(|why| why.contains("station_nodes/other")),
        "{:?}",
        snapshot.refused
    );

    // The gateway's key, certified by the pinned root for host-grants, signs a grant that holds.
    let gateway_key = Arc::new(SigningKey::generate());
    let gateway = SignerSealer(Signer::new(
        Arc::clone(&gateway_key),
        Certificate::issue(
            &root,
            "gateway",
            &gateway_key.public_key(),
            [Purpose::HostGrants].into(),
            1,
            (0.0, 4_000_000_000.0),
        ),
    ));
    registry
        .put_node_grant_once(
            &seal(
                grant_to("g", NodeSubject::Headquarters),
                &gateway,
                unix_now(),
            )
            .unwrap(),
        )
        .unwrap();
    let snapshot = source.snapshot(unix_now(), &BTreeMap::new()).unwrap();
    assert_eq!(snapshot.grants.len(), 1, "{:?}", snapshot.refused);

    // The root revokes the Station's certificate: the record signed under it is no longer believed.
    publish_revocation(
        &*backend,
        &Revocation::issue(&root, "station:me", 1, unix_now()),
        "root",
        unix_now(),
    )
    .unwrap();
    let snapshot = source.snapshot(unix_now(), &BTreeMap::new()).unwrap();
    assert!(
        snapshot.nodes.is_empty(),
        "a record under a revoked certificate stood"
    );
    assert!(
        snapshot
            .refused
            .iter()
            .any(|why| why.contains("station_nodes/me") && why.contains("revoked")),
        "{:?}",
        snapshot.refused
    );
}

#[test]
fn a_renewed_certificate_signs_the_nodes_record_again_before_the_old_one_is_revoked() {
    let world = World::new();
    let key = Arc::new(SigningKey::generate());
    let peer = Peer::new(&world, "me", false);
    let signer_after_publish = |serial: u64| {
        let source = RegistrySource::new(
            Arc::clone(&world.registry) as Arc<dyn RegistryBackend>,
            Some(Described {
                station: "me".to_owned(),
                node_id: peer.key.to_string(),
                repair_id: peer.repair.to_string(),
                endpoints: Vec::new(),
                account: "ai6".to_owned(),
                version: "1".to_owned(),
                program: String::new(),
                config: String::new(),
            }),
            Some(NodeTrust {
                checker: Arc::new(world.authority.checker()),
                sealer: Some(Arc::new(world.authority.station_with(
                    Arc::clone(&key),
                    "me",
                    false,
                    serial,
                ))),
                vault: None,
            }),
        );
        source.publish().unwrap();
        let held = world.registry.station_node("me").unwrap().unwrap();
        let signed = check(
            &held,
            "me",
            &Role::Station("me".to_owned()),
            &world.authority.checker(),
            unix_now(),
        )
        .unwrap();
        signed.serial
    };

    let first = signer_after_publish(1);
    let renewed = signer_after_publish(2);
    assert_eq!((first, renewed), (1, 2));
}

#[test]
fn a_reason_the_node_s_record_is_not_published_is_said_once_not_every_refresh() {
    use super::Publication;
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let trust = world.trust_of(state.path(), world.source());
    let fails = |why: &str| Err(io::Error::other(why.to_owned()));
    assert!(matches!(
        trust.publication(fails("no certificate")),
        Publication::Said(_)
    ));
    // The same reason every 30 seconds is the state of the Station, not news.
    for _ in 0..3 {
        assert!(matches!(
            trust.publication(fails("no certificate")),
            Publication::Quiet
        ));
    }
    // Another reason is said, and a publication after a failure that was said is said too.
    assert!(matches!(
        trust.publication(fails("the Registry is dark")),
        Publication::Said(_)
    ));
    assert!(matches!(trust.publication(Ok(())), Publication::Back));
    assert!(matches!(trust.publication(Ok(())), Publication::Quiet));
    assert!(matches!(
        trust.publication(fails("no certificate")),
        Publication::Said(_)
    ));
}
