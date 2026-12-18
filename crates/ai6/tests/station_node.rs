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

/// Two Stations on one file Registry: `b` serves its node on loopback, `a` places work there.
mod placed {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::time::Duration;

    use ai6::RegistryBackend;
    use ai6::directorates::m::theaters::TheaterAccess;
    use ai6::directorates::q::transport::{ForwardSpec, RunSpec};
    use ai6::directorates::registry::node_grants::{
        NodeGrant, NodeGrantStore as _, NodeScope, NodeSubject, StationNode,
    };
    use ai6::directorates::registry::store::FileRegistry;
    use ai6::station::identity::{open_identity, sign_station_node};
    use ai6::station::limits::NodeLimits;
    use ai6::station::node::key;
    use ai6::station::node::serve::{NodeParts, Running, start};
    use ai6::station::node::theater::{NodeAddress, RegistryNodes, StationNodes};
    use ai6::station::node::trust::{RegistrySource, Trust, TrustConfig};
    use ai6::station::plugins::Plugins;

    /// What a Theater needs of the node, and no more.
    const NEEDS: [&str; 5] = ["info", "fs.read", "fs.write", "exec", "shell"];

    pub struct Pair {
        pub registry: Arc<dyn RegistryBackend>,
        pub a_state: tempfile::TempDir,
        pub a_node_id: String,
        pub b_trust: Arc<Trust>,
        pub _node: Running,
        _held: Vec<tempfile::TempDir>,
    }

    fn grant(id: &str, allow: &[&str]) -> NodeGrant {
        NodeGrant::new(
            id,
            NodeScope::Station("b".to_owned()),
            NodeSubject::Station("a".to_owned()),
            allow.iter().map(|name| (*name).to_owned()).collect(),
            "person:test",
            1.0,
        )
    }

    impl Pair {
        /// Station `a` holds `allow` on `b`'s node, which is up and has published its record.
        pub fn new(allow: &[&str]) -> Self {
            let registry_dir = tempfile::tempdir().unwrap();
            let a_state = tempfile::tempdir().unwrap();
            let b_state = tempfile::tempdir().unwrap();
            let identities = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let registry: Arc<dyn RegistryBackend> =
                Arc::new(FileRegistry::builder(registry_dir.path()).build());
            let (a_identity, b_identity) = (
                open_identity(identities.0.path()).unwrap(),
                open_identity(identities.1.path()).unwrap(),
            );
            // `a` serves no node here: its record names the key it would answer with.
            let a_node_id = key::id(a_state.path()).unwrap().to_string();
            registry
                .publish_station_node(
                    &sign_station_node(
                        &a_identity,
                        StationNode::unsigned("a", a_node_id.clone(), Vec::new(), "ai6", "1", 1.0),
                    )
                    .unwrap(),
                )
                .unwrap();
            if !allow.is_empty() {
                registry
                    .put_node_grant_once(&grant("a-on-b", allow))
                    .unwrap();
            }
            let b_trust = Trust::new(TrustConfig::new(
                b_state.path(),
                "b",
                Arc::new(RegistrySource::new(Arc::clone(&registry), None, None)),
            ));
            b_trust.refresh().unwrap();
            let mut limits = NodeLimits::default();
            limits.listen = vec!["tcp://127.0.0.1:0".to_owned()];
            let b = start(NodeParts::new(
                b_state.path(),
                limits,
                b_trust.clone(),
                b_trust.clone(),
            ))
            .unwrap();
            registry
                .publish_station_node(
                    &sign_station_node(
                        &b_identity,
                        StationNode::unsigned(
                            "b",
                            b.id().to_string(),
                            b.endpoints().to_vec(),
                            "ai6",
                            "1",
                            1.0,
                        ),
                    )
                    .unwrap(),
                )
                .unwrap();
            Self {
                registry,
                a_state,
                a_node_id,
                b_trust,
                _node: b,
                _held: vec![registry_dir, b_state, identities.0, identities.1],
            }
        }

        /// Station `a`'s providers, finding other Stations' nodes in the Registry.
        pub fn plugins(&self) -> Plugins {
            Plugins::scan(&[]).station_nodes(Arc::new(self.nodes()))
        }

        pub fn nodes(&self) -> RegistryNodes {
            RegistryNodes::new(Arc::clone(&self.registry), "a", self.a_state.path())
                .with_life(Duration::from_millis(100))
        }

        /// `b` also grants `a` `more`, as a record of its own that lets it bind `listen`.
        pub fn grant_more(&self, id: &str, more: &[&str], listen: &[&str]) {
            let mut more = grant(id, more);
            more.forward_listen = listen.iter().map(|rule| (*rule).to_owned()).collect();
            self.registry.put_node_grant_once(&more).unwrap();
            self.b_trust.refresh().unwrap();
        }
    }

    #[test]
    fn a_station_places_a_remote_hands_run_on_another_stations_host() {
        let pair = Pair::new(&NEEDS);
        let client = pair
            .plugins()
            .theater_transport("b-host", &TheaterAccess::Station("b".to_owned()))
            .expect("the Theater is built from the node record");
        let output = client
            .run(&RunSpec {
                argv: vec!["echo".to_owned(), "from-b".to_owned()],
                ..RunSpec::default()
            })
            .expect("the command runs through b's node");
        assert_eq!(output.code, Some(0));
        assert_eq!(String::from_utf8_lossy(&output.stdout.0).trim(), "from-b");

        // The command was recorded, with its command, before it ran.
        let acts = pair
            .registry
            .list_audit_by_action("station.host.act", 50)
            .unwrap();
        assert!(
            acts.iter().any(|record| record.actor == "station:a"
                && record.resource.as_deref() == Some("station:b")
                && record.target.contains("echo from-b")),
            "{acts:?}"
        );
        let capabilities = client.probe().unwrap();
        assert!(capabilities.run && capabilities.files && capabilities.terminal);
        assert!(!capabilities.forward, "no forward was granted");
    }

    #[test]
    fn a_theater_without_a_grant_is_unreachable_naming_the_grant() {
        let pair = Pair::new(&[]);
        let client = pair
            .plugins()
            .theater_transport("b-host", &TheaterAccess::Station("b".to_owned()))
            .unwrap();
        let capabilities = client.probe().unwrap();
        assert!(!capabilities.run && !capabilities.files && !capabilities.terminal);
        let notes = capabilities.notes.join("\n");
        assert!(
            notes.contains("ai6 theater grant")
                && notes.contains(&pair.a_node_id)
                && notes.contains("station:a"),
            "the note names the grant to make: {notes}"
        );
        assert!(
            client
                .run(&RunSpec {
                    argv: vec!["echo".to_owned(), "never".to_owned()],
                    ..RunSpec::default()
                })
                .is_err(),
            "a command ran on a host that grants nothing"
        );
    }

    #[test]
    fn forward_is_offered_only_with_forward_listen() {
        let pair = Pair::new(&NEEDS);
        let client = pair
            .plugins()
            .theater_transport("b-host", &TheaterAccess::Station("b".to_owned()))
            .unwrap();
        assert!(
            !client.probe().unwrap().forward,
            "offered without forward.listen"
        );

        pair.grant_more("a-listen", &["forward.listen"], &[]);
        assert!(
            client.probe().unwrap().forward,
            "not offered with forward.listen"
        );

        // The permission is offered; what may be bound is the grant's rules, and it names none.
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let spec = ForwardSpec {
            remote_host: "127.0.0.1".to_owned(),
            remote_port: 0,
            target: format!("127.0.0.1:{}", target.local_addr().unwrap().port()),
        };
        assert!(
            client.forward(&spec).is_err(),
            "a bind was made that no rule of the grant allows"
        );

        // With a rule, the forward carries a connection to a port on `a`'s side.
        pair.grant_more("a-bind", &["forward.listen"], &["127.0.0.1:0"]);
        let forward = client.forward(&spec).expect("the node binds the forward");
        let info = forward.info().clone();
        let mut caller = TcpStream::connect((info.remote_host.as_str(), info.remote_port)).unwrap();
        caller.write_all(b"ping").unwrap();
        target.set_nonblocking(true).unwrap();
        let began = std::time::Instant::now();
        let mut arrived = loop {
            match target.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        began.elapsed() < Duration::from_secs(20),
                        "the connection to the forward did not arrive at the target"
                    );
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => panic!("{error}"),
            }
        };
        arrived.set_nonblocking(false).unwrap();
        arrived
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut got = [0_u8; 4];
        arrived.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"ping");
        // A forward ends with the connections it carries.
        drop((caller, arrived));
        forward.close().unwrap();
    }

    #[test]
    fn a_node_that_only_dials_is_reached_over_the_link_this_stations_node_holds() {
        use ai6::station::node::dial::{Dialer, Target};
        use ai6::station::node::theater::NodeLinks;

        let registry_dir = tempfile::tempdir().unwrap();
        let (a_state, b_state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let identities = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let registry: Arc<dyn RegistryBackend> =
            Arc::new(FileRegistry::builder(registry_dir.path()).build());
        let (a_identity, b_identity) = (
            open_identity(identities.0.path()).unwrap(),
            open_identity(identities.1.path()).unwrap(),
        );
        let (a_id, b_id) = (
            key::id(a_state.path()).unwrap(),
            key::id(b_state.path()).unwrap(),
        );
        // `b` listens nowhere and publishes no endpoint: it dials `a`.
        registry
            .publish_station_node(
                &sign_station_node(
                    &b_identity,
                    StationNode::unsigned("b", b_id.to_string(), Vec::new(), "ai6", "1", 1.0),
                )
                .unwrap(),
            )
            .unwrap();
        registry
            .publish_station_node(
                &sign_station_node(
                    &a_identity,
                    StationNode::unsigned("a", a_id.to_string(), Vec::new(), "ai6", "1", 1.0),
                )
                .unwrap(),
            )
            .unwrap();
        // Each node lets the other Station in: `b` takes `a`'s commands, `a` takes `b`'s link.
        registry
            .put_node_grant_once(&grant("a-on-b", &NEEDS))
            .unwrap();
        let mut reverse = NodeGrant::new(
            "b-on-a",
            NodeScope::Station("a".to_owned()),
            NodeSubject::Station("b".to_owned()),
            vec!["info".to_owned()],
            "person:test",
            1.0,
        );
        reverse.fs_roots = Vec::new();
        registry.put_node_grant_once(&reverse).unwrap();
        let trust = |station: &str, state: &std::path::Path| {
            let trust = Trust::new(TrustConfig::new(
                state,
                station,
                Arc::new(RegistrySource::new(Arc::clone(&registry), None, None)),
            ));
            trust.refresh().unwrap();
            trust
        };
        let (a_trust, b_trust) = (trust("a", a_state.path()), trust("b", b_state.path()));
        let mut a_limits = NodeLimits::default();
        a_limits.listen = vec!["tcp://127.0.0.1:0".to_owned()];
        let a = start(NodeParts::new(
            a_state.path(),
            a_limits,
            a_trust.clone(),
            a_trust,
        ))
        .unwrap();
        let mut b_limits = NodeLimits::default();
        b_limits.listen = Vec::new();
        let b = start(NodeParts::new(
            b_state.path(),
            b_limits,
            b_trust.clone(),
            b_trust,
        ))
        .unwrap();
        let mut dialer = Dialer::new(Arc::clone(b.node()));
        dialer.follow(&[Target {
            entry: "a".to_owned(),
            peer: a_id,
            endpoint: a.endpoints()[0].clone(),
        }]);
        let began = std::time::Instant::now();
        while a.node().peer(&b_id).is_none() {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "the node that dials never linked"
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        let links = NodeLinks::default();
        let nodes = RegistryNodes::new(Arc::clone(&registry), "a", a_state.path())
            .with_life(Duration::from_millis(100));
        let client = Plugins::scan(&[])
            .station_nodes(Arc::new(nodes.through(links.clone())))
            .theater_transport("b-host", &TheaterAccess::Station("b".to_owned()))
            .unwrap();
        // Until this Station's node is known to the Theater, the link that carries it is not held.
        let probe = client.probe().unwrap();
        assert!(
            !probe.run,
            "reached a node that only dials without its link"
        );
        assert!(
            probe.notes.join("\n").contains("publishes no endpoint"),
            "{:?}",
            probe.notes
        );

        links.set(Arc::clone(a.node()));
        let output = client
            .run(&RunSpec {
                argv: vec!["echo".to_owned(), "over-the-held-link".to_owned()],
                ..RunSpec::default()
            })
            .expect("the command runs through the link b dialed");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout.0).trim(),
            "over-the-held-link"
        );
        drop(dialer);
    }

    /// Station `a`'s own nodes, counting how often one is asked for.
    struct Counting {
        inner: RegistryNodes,
        asked: std::sync::atomic::AtomicUsize,
    }

    impl StationNodes for Counting {
        fn own(&self) -> &str {
            self.inner.own()
        }
        fn key_file(&self) -> std::path::PathBuf {
            self.inner.key_file()
        }
        fn timeout(&self) -> Duration {
            self.inner.timeout()
        }
        fn life(&self) -> Duration {
            self.inner.life()
        }
        fn address(&self, station: &str) -> Result<NodeAddress, String> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.inner.address(station)
        }
        fn sink(&self) -> Arc<dyn ai6::station::node::audit::AuditSink> {
            self.inner.sink()
        }
    }

    #[test]
    fn the_local_theater_never_goes_through_the_node() {
        let pair = Pair::new(&NEEDS);
        let nodes = Arc::new(Counting {
            inner: pair.nodes(),
            asked: std::sync::atomic::AtomicUsize::new(0),
        });
        let plugins = Plugins::scan(&[]).station_nodes(nodes.clone());
        let client = plugins
            .theater_transport("local", &TheaterAccess::Local)
            .unwrap();
        let output = client
            .run(&RunSpec {
                argv: vec!["echo".to_owned(), "here".to_owned()],
                ..RunSpec::default()
            })
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout.0).trim(), "here");
        assert_eq!(
            nodes.asked.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the Station's own host asked another Station's node"
        );
        assert!(
            pair.registry
                .list_audit_by_action("station.host.act", 10)
                .unwrap()
                .is_empty(),
            "a command on the Station's own host was recorded as an act on a node"
        );
    }
}
