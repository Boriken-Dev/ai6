//! The node with its trust over a file Registry: a grant taken away in the Registry ends a
//! stream that is running.
#![cfg(unix)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use ai6::directorates::registry::node_grants::{
    NodeGrant, NodeGrantStore as _, NodeScope, NodeSubject, StationNode,
};
use ai6::directorates::registry::store::FileRegistry;
use ai6::station::identity::{open_identity, sign_station_node};
use ai6::station::limits::NodeLimits;
use ai6::station::node::refresh::keep_fresh;
use ai6::station::node::serve::{NodeParts, start};
use ai6::station::node::trust::{RegistrySource, Trust, TrustConfig};
use ai6::{RegistryBackend, bounds::Seconds};
use bohio::config::{NodeConfig, Span};
use bohio_client::Error;
use bohio_client::connect::Connection;
use bohio_client::exec::{Event, Exec};
use bohio_client::link::Settings;
use bohio_proto::exec::Request;
use cabuya::auth::{Identity, Method, Proof, Trust as Pinned};
use coqui_transport::Failure;

const WAIT: Duration = Duration::from_secs(30);
const RECHECK: Duration = Duration::from_millis(500);

#[test]
fn a_deleted_grant_ends_a_running_stream_at_recheck() {
    let registry_dir = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let station_dir = tempfile::tempdir().unwrap();
    let registry: Arc<dyn RegistryBackend> =
        Arc::new(FileRegistry::builder(registry_dir.path()).build());

    // A Station "c": its identity signs the record that names its node's key.
    let station = open_identity(station_dir.path()).unwrap();
    let client = Identity::generate(Method::DEFAULT).unwrap();
    let record = StationNode::unsigned(
        "c",
        client.peer_id().to_string(),
        Vec::new(),
        "ai6",
        "1",
        1.0,
    );
    registry
        .publish_station_node(&sign_station_node(&station, record).unwrap())
        .unwrap();
    registry
        .put_node_grant_once(&NodeGrant::new(
            "c-exec",
            NodeScope::Station("me".to_owned()),
            NodeSubject::Station("c".to_owned()),
            vec!["exec".to_owned()],
            "person:test",
            1.0,
        ))
        .unwrap();

    let refresh = Duration::from_millis(300);
    let trust = Trust::new(TrustConfig::new(
        state.path(),
        "me",
        Arc::new(RegistrySource::new(Arc::clone(&registry), None, None)),
    ));
    trust.refresh().unwrap();
    let mut limits = NodeLimits::default();
    limits.listen = vec!["tcp://127.0.0.1:0".to_owned()];
    limits.refresh = Seconds(refresh);
    let mut config = NodeConfig::default();
    config.link.recheck = Span(RECHECK);
    let mut node =
        start(NodeParts::new(state.path(), limits, trust.clone(), trust.clone()).config(config))
            .unwrap();
    keep_fresh(&mut node, trust, refresh, Vec::new(), "me".to_owned());

    let proof = Proof::builder(client)
        .responders(Pinned::pinned([node.id()]))
        .build()
        .unwrap();
    let link = Connection::connect_tcp(
        node.tcp_address().unwrap(),
        WAIT,
        &proof,
        &Settings::default(),
    )
    .expect("the Station's node key is accepted");
    let exec = Exec::start(&link, &Request::argv(["sleep", "120"])).unwrap();
    let Ok(Some(Event::Started { .. })) = exec.next(Some(WAIT)) else {
        panic!("the process did not start");
    };

    assert!(
        registry
            .revoke_node_grant("c-exec", "person:test", 2.0)
            .unwrap()
    );
    let began = Instant::now();
    let error = loop {
        match exec.next(Some(Duration::from_millis(100))) {
            Err(Error::Timeout) | Ok(_) => {}
            Err(error) => break error,
        }
        assert!(
            began.elapsed() < WAIT,
            "the stream was not ended by the deleted grant"
        );
    };
    assert!(
        matches!(error, Error::Transport(Failure::Permission)),
        "the stream ended another way: {error:?}"
    );
    assert!(
        began.elapsed() <= Duration::from_millis(300) + RECHECK * 2 + Duration::from_secs(3),
        "the grant took too long to end the stream: {:?}",
        began.elapsed()
    );
    node.stop();
}
