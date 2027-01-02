use std::sync::Arc;
use std::time::Duration;

use bohio_client::connect::Connection;
use bohio_client::control::Control;
use bohio_client::dial::Address;
use bohio_client::link::Settings;
use cabuya::auth::{Identity, Method, Proof, Trust};

use super::local::{LocalGrant, LocalGrants, LocalTrust};
use super::lock::NodeLock;
use super::serve::{Hosting, NodeParts, Running, host_unless_held, start};
use super::{key, settings};
use crate::station::limits::NodeLimits;

#[cfg(feature = "publisher")]
mod older;

const WAIT: Duration = Duration::from_secs(30);

/// Limits that listen on a loopback port of the system's choosing.
fn loopback() -> NodeLimits {
    NodeLimits {
        listen: vec!["tcp://127.0.0.1:0".to_owned()],
        ..NodeLimits::default()
    }
}

fn parts(dir: &std::path::Path) -> NodeParts {
    let trust = Arc::new(LocalTrust::new(dir));
    NodeParts::new(dir, loopback(), trust.clone(), trust)
}

/// A client link to `node` proven as `identity`, which must pin the node's id.
fn connect(node: &Running, identity: Identity) -> Result<Connection, bohio_client::Error> {
    let proof = Proof::builder(identity)
        .responders(Trust::pinned([node.id()]))
        .build()
        .expect("a proof");
    let settings = Settings::default();
    let mut opening = settings.opening();
    opening.within = WAIT;
    let address = node.tcp_address().expect("a tcp listener");
    let address = Address::parse(&format!("tcp://{address}")).expect("an address");
    Connection::connect(&address, &opening, &proof, &settings)
}

#[test]
fn a_node_serves_info_to_a_locally_granted_peer() {
    let dir = tempfile::tempdir().unwrap();
    let client = Identity::generate(Method::DEFAULT).unwrap();
    LocalGrants::new(dir.path())
        .add(LocalGrant::new(
            client.peer_id().to_string(),
            vec!["info".to_owned()],
            0.0,
        ))
        .unwrap();
    let node = start(parts(dir.path())).unwrap();
    let link = connect(&node, client).expect("the granted peer links");
    let info = Control::open(&link)
        .unwrap()
        .info(Some(WAIT))
        .expect("the granted peer reads info");
    assert!(!info.os.is_empty(), "the node answered its capabilities");

    // A key no local grant names proves itself and is refused: nothing is served to it.
    let stranger = Identity::generate(Method::DEFAULT).unwrap();
    let refused = connect(&node, stranger)
        .and_then(|link| Control::open(&link)?.info(Some(Duration::from_secs(5))));
    assert!(refused.is_err(), "a peer with no grant read info");
}

/// Bohío is built without its provider programs, and reports each one a node names as failed.
#[test]
fn a_node_names_no_provider_that_this_build_cannot_start() {
    let dir = tempfile::tempdir().unwrap();
    let node = start(parts(dir.path())).unwrap();
    let report = node.node().sources().libraries();
    assert!(report.programs.is_empty(), "{:?}", report.programs);
    assert!(report.libraries.is_empty(), "{:?}", report.libraries);
}

#[test]
fn a_second_holder_of_the_lock_serves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let first = NodeLock::acquire(dir.path())
        .unwrap()
        .expect("the first holder");
    assert!(
        NodeLock::acquire(dir.path()).unwrap().is_none(),
        "a second holder took the lock"
    );
    drop(first);
    assert!(
        NodeLock::acquire(dir.path()).unwrap().is_some(),
        "the lock is not free after its holder ended"
    );
}

#[test]
fn serve_runs_the_node_in_process_only_without_the_service() {
    let dir = tempfile::tempdir().unwrap();
    // The service: it holds the lock for as long as it runs.
    let service = NodeLock::acquire(dir.path())
        .unwrap()
        .expect("the service's lock");
    let beside = host_unless_held(dir.path(), || start(parts(dir.path()))).unwrap();
    assert!(
        matches!(beside, Hosting::Elsewhere),
        "the Station served the node beside the service"
    );
    drop(service);
    match host_unless_held(dir.path(), || start(parts(dir.path()))).unwrap() {
        Hosting::Serving(node, _lock) => {
            assert_eq!(node.endpoints().len(), 1, "one listener, as asked");
            assert!(node.tcp_address().is_some());
        }
        Hosting::Elsewhere => panic!("the Station did not serve the node without the service"),
    }
}

#[test]
fn the_key_file_is_private_and_reused() {
    let dir = tempfile::tempdir().unwrap();
    let first = key::id(dir.path()).unwrap();
    let file = key::path(dir.path());
    assert!(
        crate::private_file::is_owner_only(&file).unwrap(),
        "the key file is open to more than its owner"
    );
    assert_eq!(
        key::id(dir.path()).unwrap(),
        first,
        "a second start made a new key"
    );
    // The node serves under that key.
    let node = start(parts(dir.path())).unwrap();
    assert_eq!(node.id(), first);
}

#[test]
fn the_settings_kept_serve_a_start_that_cannot_read_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let held = NodeLimits {
        listen: vec!["tcp://127.0.0.1:7".to_owned()],
        releases_keep: 5,
        ..NodeLimits::default()
    };
    let read = settings::resolve(dir.path(), Some(held.clone())).unwrap();
    assert_eq!(read.source, settings::Source::Record);
    let later = settings::resolve(dir.path(), None).unwrap();
    assert_eq!(later.source, settings::Source::Cache);
    assert_eq!(later.limits, held);
    let fresh = tempfile::tempdir().unwrap();
    let none = settings::resolve(fresh.path(), None).unwrap();
    assert_eq!(none.source, settings::Source::Defaults);
    assert_eq!(none.limits, NodeLimits::default());
    let broken = NodeLimits {
        releases_keep: 0,
        ..NodeLimits::default()
    };
    assert!(settings::resolve(fresh.path(), Some(broken)).is_err());
}

/// A Registry that says Station `b`'s node has the key `peer`.
struct OneStation(String);

impl super::trust::Source for OneStation {
    fn snapshot(
        &self,
        now: f64,
        _floors: &std::collections::BTreeMap<String, f64>,
    ) -> std::io::Result<super::trust::Snapshot> {
        let mut snapshot = super::trust::Snapshot::default();
        snapshot.taken_at = now;
        snapshot.nodes = vec![
            crate::directorates::registry::node_grants::StationNode::unsigned(
                "b",
                self.0.clone(),
                Vec::new(),
                "account",
                "test",
                now,
            ),
        ];
        Ok(snapshot)
    }

    fn audit_local_grant(
        &self,
        _station: &str,
        _notice: &super::trust::LocalGrantNotice,
    ) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_station_of_the_fleet_is_granted_git_on_what_the_node_lends_and_no_one_else() {
    use bohio::policy::Permission;

    use crate::station::share::{Share, Shares};

    let dir = tempfile::tempdir().unwrap();
    let b = Identity::generate(Method::DEFAULT).unwrap();
    let stranger = Identity::generate(Method::DEFAULT).unwrap();
    let shares = Shares::new(dir.path().join("shared"));
    shares.set(vec![
        Share {
            operation: "G".to_owned(),
            path: "/work/g".into(),
            stations: Vec::new(),
        },
        Share {
            operation: "H".to_owned(),
            path: "/work/h".into(),
            stations: vec!["c".to_owned()],
        },
    ]);
    let trust = super::trust::Trust::new(
        super::trust::TrustConfig::new(
            dir.path(),
            "a",
            Arc::new(OneStation(b.peer_id().to_string())),
        )
        .shares(shares),
    );
    trust.refresh().unwrap();

    let grant = trust
        .grant_of(&b.peer_id())
        .unwrap()
        .expect("a Station of the fleet is accepted");
    assert!(grant.allows(Permission::Git));
    assert_eq!(grant.git_read(), [std::path::PathBuf::from("/work/g")]);
    assert_eq!(grant.git_write(), [dir.path().join("shared")]);
    for other in Permission::ALL.iter().filter(|p| **p != Permission::Git) {
        assert!(!grant.allows(*other), "{other:?} came with git");
    }
    assert!(
        trust.grant_of(&stranger.peer_id()).unwrap().is_none(),
        "a key no Station's record names was granted something"
    );
}
