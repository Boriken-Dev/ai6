use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cabuya::auth::{Identity as NodeKey, Method};
use coqui_peer::PeerId;

use super::*;
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::store::{AuditStore as _, FileRegistry, StationStore as _};
use crate::station::identity::{Identity, open_identity, sign_station_node};

/// A Station: its own identity (that signs its node record) and the key of its node.
struct Peer {
    station: &'static str,
    identity: Identity,
    key: PeerId,
    _dir: tempfile::TempDir,
}

impl Peer {
    fn new(station: &'static str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let identity = open_identity(dir.path()).unwrap();
        let key = NodeKey::generate(Method::DEFAULT).unwrap().peer_id();
        Self {
            station,
            identity,
            key,
            _dir: dir,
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
    }

    fn signed(&self) -> StationNode {
        sign_station_node(&self.identity, self.record()).unwrap()
    }
}

fn registry() -> (Arc<FileRegistry>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (Arc::new(FileRegistry::builder(dir.path()).build()), dir)
}

/// A source over a Registry that can be made unreadable.
struct Flaky {
    inner: RegistrySource,
    dark: AtomicBool,
}

impl Flaky {
    fn new(registry: Arc<FileRegistry>) -> Arc<Self> {
        let registry: Arc<dyn RegistryBackend> = registry;
        Arc::new(Self {
            inner: RegistrySource::new(registry, None, None),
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
    fn snapshot(&self, now: f64) -> io::Result<Snapshot> {
        self.check()?;
        self.inner.snapshot(now)
    }

    fn seed(&self, grant: &NodeGrant) -> io::Result<()> {
        self.check()?;
        self.inner.seed(grant)
    }

    fn audit_local_grant(&self, station: &str, peer: &str, at: f64) -> io::Result<()> {
        self.check()?;
        self.inner.audit_local_grant(station, peer, at)
    }
}

fn trust_of(dir: &Path, source: Arc<dyn Source>) -> Arc<Trust> {
    Trust::new(TrustConfig::new(dir, "me", source))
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
fn headquarters_follows_the_lease() {
    let (registry, _dir) = registry();
    let state = tempfile::tempdir().unwrap();
    let (a, b) = (Peer::new("a"), Peer::new("b"));
    registry.publish_station_node(&a.signed()).unwrap();
    registry.publish_station_node(&b.signed()).unwrap();
    assert!(registry.elect("a", Duration::from_millis(200)).unwrap());
    let trust = trust_of(state.path(), Flaky::new(Arc::clone(&registry)));
    trust.refresh().unwrap();
    // The default grant is to Headquarters, so the holder of the lease is accepted and nobody else.
    assert!(trust.is_accepted(&a.key), "the lease holder was refused");
    assert!(
        !trust.is_accepted(&b.key),
        "a Station that does not hold the lease was accepted"
    );

    std::thread::sleep(Duration::from_millis(400));
    assert!(registry.elect("b", Duration::from_secs(60)).unwrap());
    trust.refresh().unwrap();
    assert!(
        trust.is_accepted(&b.key),
        "the new holder of the lease was refused"
    );
    assert!(
        !trust.is_accepted(&a.key),
        "the old holder of the lease was still accepted"
    );
}

#[test]
fn a_dark_registry_answers_from_the_last_good_cache() {
    let (registry, _dir) = registry();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new("a");
    registry.publish_station_node(&a.signed()).unwrap();
    registry.elect("a", Duration::from_secs(60)).unwrap();
    let source = Flaky::new(Arc::clone(&registry));
    let trust = trust_of(state.path(), source.clone());
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&a.key));

    source.dark.store(true, Ordering::SeqCst);
    assert!(trust.refresh().is_err());
    assert!(trust.dark());
    assert!(
        trust.is_accepted(&a.key),
        "a dark Registry ended a grant that was never taken away"
    );
    assert!(
        trust
            .grant(&a.key)
            .unwrap()
            .allows(bohio::policy::Permission::Exec)
    );

    // A restart while the Registry is dark starts from what the last run kept.
    let restarted = trust_of(state.path(), source.clone());
    assert!(
        restarted.is_accepted(&a.key),
        "the kept copy was not read at start"
    );

    // With nothing kept and nothing readable, the Registry's side answers no one.
    let fresh = tempfile::tempdir().unwrap();
    let nothing = trust_of(fresh.path(), source);
    assert!(nothing.refresh().is_err());
    assert!(
        !nothing.is_accepted(&a.key),
        "a node with no grants and no cache accepted a key"
    );
}

#[test]
fn an_unsigned_station_node_record_is_not_trusted() {
    let (registry, _dir) = registry();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new("a");
    registry
        .put_node_grant_once(&grant_to("g", NodeSubject::Station("a".to_owned())))
        .unwrap();
    let trust = trust_of(state.path(), Flaky::new(Arc::clone(&registry)));

    registry.publish_station_node(&a.record()).unwrap();
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&a.key), "an unsigned record named a key");

    // A signed record that was changed after it was signed does not hold either.
    let mut moved = a.signed();
    moved.node_id = Peer::new("a").key.to_string();
    registry.publish_station_node(&moved).unwrap();
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&moved.node_id.parse().unwrap()));
    assert!(!trust.is_accepted(&a.key));

    registry.publish_station_node(&a.signed()).unwrap();
    trust.refresh().unwrap();
    assert!(trust.is_accepted(&a.key), "a signed record was refused");
}

#[test]
fn a_deleted_default_grant_is_not_made_again() {
    let (registry, _dir) = registry();
    let state = tempfile::tempdir().unwrap();
    let trust = trust_of(state.path(), Flaky::new(Arc::clone(&registry)));
    trust.refresh().unwrap();
    let made = registry
        .node_grant("default:me")
        .unwrap()
        .expect("the default grant");
    assert_eq!(made.subject, NodeSubject::Headquarters);
    assert_eq!(made.node, NodeScope::Station("me".to_owned()));
    assert!(
        registry
            .revoke_node_grant("default:me", "person:test", 2.0)
            .unwrap()
    );

    // The node starts again: it does not make the grant a person took away.
    let restarted = trust_of(state.path(), Flaky::new(Arc::clone(&registry)));
    restarted.refresh().unwrap();
    assert_eq!(registry.node_grant("default:me").unwrap(), None);
    assert!(registry.node_grants().unwrap().is_empty());
}

#[test]
fn a_local_grant_is_audited_when_the_registry_returns() {
    let (registry, _dir) = registry();
    let state = tempfile::tempdir().unwrap();
    let source = Flaky::new(Arc::clone(&registry));
    let trust = trust_of(state.path(), source.clone());
    let peer = NodeKey::generate(Method::DEFAULT).unwrap().peer_id();
    trust
        .local()
        .add(super::super::local::LocalGrant::new(
            peer.to_string(),
            vec!["exec".to_owned()],
            5.0,
        ))
        .unwrap();

    // Dark: the grant works at once and nothing is recorded.
    source.dark.store(true, Ordering::SeqCst);
    assert!(trust.refresh().is_err());
    assert!(
        trust.is_accepted(&peer),
        "a local grant needed the Registry"
    );
    assert!(
        registry
            .list_audit_by_action(LOCAL_GRANT_ACTION, 10)
            .unwrap()
            .is_empty()
    );

    source.dark.store(false, Ordering::SeqCst);
    trust.refresh().unwrap();
    let audited = registry
        .list_audit_by_action(LOCAL_GRANT_ACTION, 10)
        .unwrap();
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].target, peer.to_string());
    assert_eq!(audited[0].resource.as_deref(), Some("station:me"));
    trust.refresh().unwrap();
    assert_eq!(
        registry
            .list_audit_by_action(LOCAL_GRANT_ACTION, 10)
            .unwrap()
            .len(),
        1,
        "a local grant was audited twice"
    );
}

#[test]
fn a_grant_that_ended_or_is_for_another_node_gives_nothing() {
    let (registry, _dir) = registry();
    let state = tempfile::tempdir().unwrap();
    let a = Peer::new("a");
    registry.publish_station_node(&a.signed()).unwrap();
    let mut ended = grant_to("ended", NodeSubject::Station("a".to_owned()));
    ended.expires_at = Some(100.0);
    let mut other = grant_to("other", NodeSubject::Station("a".to_owned()));
    other.node = NodeScope::Station("elsewhere".to_owned());
    registry.put_node_grant_once(&ended).unwrap();
    registry.put_node_grant_once(&other).unwrap();
    let config = TrustConfig::new(state.path(), "me", Flaky::new(Arc::clone(&registry)))
        .clock(Arc::new(|| 200.0));
    let trust = Trust::new(config);
    trust.refresh().unwrap();
    assert!(!trust.is_accepted(&a.key));
}

#[test]
fn strangers_keep_the_newest_sixty_four() {
    let (registry, _dir) = registry();
    let state = tempfile::tempdir().unwrap();
    let trust = trust_of(state.path(), Flaky::new(registry));
    let material = coqui_peer::KeyMaterial::new("noise", "PUBLIC KEY", vec![1; 32]).unwrap();
    let mut last = None;
    for _ in 0..(STRANGERS_KEPT + 6) {
        let peer = NodeKey::generate(Method::DEFAULT).unwrap().peer_id();
        trust.stranger(&peer, &material, None);
        last = Some(peer);
    }
    let seen = trust.strangers();
    assert_eq!(seen.len(), STRANGERS_KEPT);
    assert_eq!(seen.last().unwrap().peer, last.unwrap().to_string());
}
