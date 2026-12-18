use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
            vec!["tcp://host:17630".to_owned()],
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
        Trust::new(TrustConfig::new(dir, "me", source))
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

fn grant_to(id: &str, subject: NodeSubject) -> NodeGrant {
    NodeGrant::new(
        id,
        NodeScope::Every,
        subject,
        vec!["info".to_owned()],
        "person:test",
        1.0,
    )
}

#[test]
fn headquarters_follows_the_lease_and_is_the_repair_key() {
    let world = World::new();
    let state = tempfile::tempdir().unwrap();
    let (a, b) = (Peer::new(&world, "a", true), Peer::new(&world, "b", true));
    world.registry.publish_station_node(&a.signed()).unwrap();
    world.registry.publish_station_node(&b.signed()).unwrap();
    assert!(
        world
            .registry
            .elect("a", Duration::from_millis(300))
            .unwrap()
    );
    let trust = world.trust_of(state.path(), world.source());
    trust.refresh().unwrap();
    // The default grant is to Headquarters, which is the lease holder's repair key and nobody else.
    assert!(trust.is_accepted(&a.repair), "the lease holder was refused");
    assert!(
        !trust.is_accepted(&b.repair),
        "a Station that does not hold the lease was accepted"
    );
    assert!(
        !trust.is_accepted(&a.key),
        "the lease holder's node key, which a Theater's work dials with, was Headquarters"
    );

    std::thread::sleep(Duration::from_millis(500));
    assert!(world.registry.elect("b", Duration::from_secs(60)).unwrap());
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
    assert!(!trust.is_accepted(&a.key), "no grant names the Station");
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
    assert!(!trust.is_accepted(&a.key), "an unsigned grant was believed");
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
    assert!(trust.is_accepted(&a.key));
    std::thread::sleep(Duration::from_millis(5));
    world
        .registry
        .revoke_node_grant("g", "person:test", unix_now(), Some(&world.gateway))
        .unwrap();
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&a.key));
    // The old signed grant is written back over the tombstone.
    world.registry.put_node_grant_over("g", &live);
    trust.refresh().unwrap();
    assert!(
        !trust.is_accepted(&a.key),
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
