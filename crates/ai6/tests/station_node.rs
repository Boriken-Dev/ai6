//! The node with its trust over a file Registry: a grant taken away in the Registry ends a
//! stream that is running, and the documents it believes are the ones its roots vouch for.
#![cfg(unix)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use ai6::directorates::registry::node_grants::{
    NodeGrant, NodeGrantStore as _, NodeScope, NodeSubject, StationNode, seal,
};
use ai6::directorates::registry::node_seal::fixtures::Authority;
use ai6::directorates::registry::node_seal::{SignerSealer, StationSealer};
use ai6::directorates::registry::store::FileRegistry;
use ai6::station::limits::NodeLimits;
use ai6::station::node::refresh::keep_fresh;
use ai6::station::node::serve::{NodeParts, start};
use ai6::station::node::trust::{NodeTrust, RegistrySource, Trust, TrustConfig};
use ai6::{RegistryBackend, bounds::Seconds};
use bohio::config::{NodeConfig, Span};
use bohio_client::Error;
use bohio_client::connect::Connection;
use bohio_client::dial::Address;
use bohio_client::exec::{Event, Exec};
use bohio_client::link::Settings;
use bohio_proto::exec::Request;
use cabuya::auth::{Identity, Method, Proof, Trust as Pinned};
use coqui_transport::Failure;

const WAIT: Duration = Duration::from_secs(30);
const RECHECK: Duration = Duration::from_millis(500);

fn now() -> f64 {
    ai6::station::node::local::unix_now()
}

/// What a node of Station `station` believes the Registry by: the roots `authority` made, and the
/// key `sealer` signs with.
fn source(
    registry: &Arc<dyn RegistryBackend>,
    authority: &Authority,
    sealer: Option<Arc<StationSealer>>,
) -> Arc<RegistrySource> {
    Arc::new(RegistrySource::new(
        Arc::clone(registry),
        None,
        Some(NodeTrust {
            checker: Arc::new(authority.checker()),
            sealer: sealer
                .map(|sealer| sealer as Arc<dyn ai6::directorates::registry::node_grants::Sealer>),
            vault: None,
        }),
    ))
}

#[test]
fn a_deleted_grant_ends_a_running_stream_and_the_process_at_recheck() {
    let registry_dir = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let registry: Arc<dyn RegistryBackend> =
        Arc::new(FileRegistry::builder(registry_dir.path()).build());
    let authority = Authority::new();
    let gateway: SignerSealer = authority.gateway();

    // A Station "c": its certified key signs the record that names its node's key.
    let station = authority.station("c", false);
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
        .publish_station_node(&seal(record, &station, now()).unwrap())
        .unwrap();
    let grant = NodeGrant::new(
        "c-exec",
        NodeScope::Station("me".to_owned()),
        NodeSubject::Station("c".to_owned()),
        vec!["exec".to_owned()],
        "person:test",
        1.0,
    );
    registry
        .put_node_grant_once(&seal(grant, &gateway, now()).unwrap())
        .unwrap();

    let refresh = Duration::from_millis(300);
    let trust = Trust::new(TrustConfig::new(
        state.path(),
        "me",
        source(&registry, &authority, None),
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
    let settings = Settings::default();
    let mut opening = settings.opening();
    opening.within = WAIT;
    let address = Address::parse(&format!("tcp://{}", node.tcp_address().unwrap())).unwrap();
    let link = Connection::connect(&address, &opening, &proof, &settings)
        .expect("the Station's node key is accepted");
    // The command writes its own process ID, so what became of the process can be asked.
    let pid_file = scratch.path().join("pid");
    let script = format!("echo $$ > {}; exec sleep 120", pid_file.display());
    let exec = Exec::start(&link, &Request::argv(["sh", "-c", script.as_str()])).unwrap();
    let Ok(Some(Event::Started { .. })) = exec.next(Some(WAIT)) else {
        panic!("the process did not start");
    };
    let began = Instant::now();
    let pid = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = text.trim().parse::<u32>()
        {
            break pid;
        }
        assert!(
            began.elapsed() < WAIT,
            "the command never wrote its process ID"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let alive = |pid: u32| {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .output()
            .is_ok_and(|done| done.status.success())
    };
    assert!(alive(pid), "the command is not running to begin with");

    assert!(
        registry
            .revoke_node_grant("c-exec", "person:test", now(), Some(&gateway))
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
    // What ended was the command on the host, not only the stream to it.
    let gone = Instant::now();
    while alive(pid) {
        assert!(
            gone.elapsed() < Duration::from_secs(10),
            "the stream ended and `sleep 120` on the host kept running"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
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
        NodeGrant, NodeGrantStore as _, NodeScope, NodeSubject, StationNode, seal,
    };
    use ai6::directorates::registry::node_seal::fixtures::Authority;
    use ai6::directorates::registry::node_seal::{SignerSealer, StationSealer, TrustChecker};
    use ai6::directorates::registry::store::FileRegistry;
    use ai6::station::limits::NodeLimits;
    use ai6::station::node::audit::{AuditConfig, AuditEvents};
    use ai6::station::node::key;
    use ai6::station::node::serve::{NodeParts, Running, start};
    use ai6::station::node::theater::{NodeAddress, RegistryNodes, StationNodes};
    use ai6::station::node::trust::{Trust, TrustConfig};
    use ai6::station::plugins::Plugins;

    use super::{now, source};

    /// What a Theater needs of the node, and no more.
    const NEEDS: [&str; 5] = ["info", "fs.read", "fs.write", "exec", "shell"];

    pub struct Pair {
        pub registry: Arc<dyn RegistryBackend>,
        pub authority: Authority,
        pub gateway: SignerSealer,
        pub a_state: tempfile::TempDir,
        pub a_node_id: String,
        pub b_trust: Arc<Trust>,
        pub b_events: Arc<AuditEvents>,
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
        /// Station `a` holds `allow` on `b`'s node, which is up and has published its record. `a`
        /// holds the Headquarters lease and is eligible to.
        pub fn new(allow: &[&str]) -> Self {
            let registry_dir = tempfile::tempdir().unwrap();
            let a_state = tempfile::tempdir().unwrap();
            let b_state = tempfile::tempdir().unwrap();
            let registry: Arc<dyn RegistryBackend> =
                Arc::new(FileRegistry::builder(registry_dir.path()).build());
            let authority = Authority::new();
            let gateway = authority.gateway();
            let a = Arc::new(authority.station("a", true));
            let b = Arc::new(authority.station("b", false));
            // `a` serves no node here: its record names the keys it would answer and repair with.
            let a_node_id = key::id(a_state.path()).unwrap().to_string();
            let a_repair_id = key::repair_id(a_state.path()).unwrap().to_string();
            registry
                .publish_station_node(
                    &seal(
                        StationNode::unsigned("a", a_node_id.clone(), Vec::new(), "ai6", "1", 1.0)
                            .repairing(a_repair_id),
                        &*a,
                        now(),
                    )
                    .unwrap(),
                )
                .unwrap();
            registry.elect("a", Duration::from_secs(600)).unwrap();
            if !allow.is_empty() {
                registry
                    .put_node_grant_once(&seal(grant("a-on-b", allow), &gateway, now()).unwrap())
                    .unwrap();
            }
            let b_trust = Trust::new(
                TrustConfig::new(
                    b_state.path(),
                    "b",
                    source(&registry, &authority, Some(Arc::clone(&b))),
                )
                .headquarters_stations(vec!["a".to_owned()]),
            );
            b_trust.refresh().unwrap();
            let mut limits = NodeLimits::default();
            limits.listen = vec!["tcp://127.0.0.1:0".to_owned()];
            let b_events = AuditEvents::start(AuditConfig::new(
                b_state.path(),
                "b",
                b_trust.clone(),
                b_trust.clone(),
            ))
            .unwrap();
            let b_node = start(
                NodeParts::new(b_state.path(), limits, b_trust.clone(), b_trust.clone())
                    .events(b_events.clone()),
            )
            .unwrap();
            registry
                .publish_station_node(
                    &seal(
                        StationNode::unsigned(
                            "b",
                            b_node.id().to_string(),
                            b_node.endpoints().to_vec(),
                            "ai6",
                            "1",
                            1.0,
                        ),
                        &*b,
                        now(),
                    )
                    .unwrap(),
                )
                .unwrap();
            Self {
                registry,
                authority,
                gateway,
                a_state,
                a_node_id,
                b_trust,
                b_events,
                _node: b_node,
                _held: vec![registry_dir, b_state],
            }
        }

        /// Station `a`'s providers, finding other Stations' nodes in the Registry.
        pub fn plugins(&self) -> Plugins {
            Plugins::scan(&[]).station_nodes(Arc::new(self.nodes()))
        }

        pub fn nodes(&self) -> RegistryNodes {
            RegistryNodes::new(Arc::clone(&self.registry), "a", self.a_state.path())
                .with_life(Duration::from_millis(100))
                .checked_by(Arc::new(TrustChecker(self.authority.trust())))
        }

        /// `b` also grants `a` `more`, as a record of its own that lets it bind `listen`.
        pub fn grant_more(&self, id: &str, more: &[&str], listen: &[&str]) {
            let mut more = grant(id, more);
            more.forward_listen = listen.iter().map(|rule| (*rule).to_owned()).collect();
            self.registry
                .put_node_grant_once(&seal(more, &self.gateway, now()).unwrap())
                .unwrap();
            self.b_trust.refresh().unwrap();
        }
    }

    #[test]
    fn a_station_places_a_remote_hands_run_on_another_stations_host() {
        let pair = Pair::new(&NEEDS);
        let marker = tempfile::NamedTempFile::new().unwrap();
        let client = pair
            .plugins()
            .theater_transport("b-host", &TheaterAccess::Station("b".to_owned()))
            .expect("the Theater is built from the node record");
        let script = format!("echo from-b > {}", marker.path().display());
        let output = client
            .run(&RunSpec {
                argv: vec!["sh".to_owned(), "-c".to_owned(), script],
                ..RunSpec::default()
            })
            .expect("the command runs through b's node");
        assert_eq!(output.code, Some(0));
        assert_eq!(
            std::fs::read_to_string(marker.path()).unwrap().trim(),
            "from-b"
        );

        // What shows it ran through b's node: b's node opened the stream, for Station a's key.
        pair.b_events.flush();
        let opened = pair
            .registry
            .list_audit_by_action("station.host.opened", 50)
            .unwrap();
        assert!(
            opened.iter().any(|record| record.actor == "station:a"
                && record.resource.as_deref() == Some("station:b")),
            "b's node did not record a stream opened for a: {opened:?}"
        );
        // The command was recorded, with its command, before it ran.
        let acts = pair
            .registry
            .list_audit_by_action("station.host.act", 50)
            .unwrap();
        assert!(
            acts.iter().any(|record| record.actor == "station:a"
                && record.resource.as_deref() == Some("station:b")
                && record.target.contains(r#""sh","-c""#)),
            "{acts:?}"
        );
        let capabilities = client.probe().unwrap();
        assert!(capabilities.run && capabilities.files && capabilities.terminal);
        assert!(!capabilities.forward, "no forward was granted");
    }

    #[test]
    fn a_theater_on_the_lease_holder_does_not_hold_headquarters() {
        // `a` holds the lease and is eligible. `b` grants only what its own node does by default:
        // the default grant, which is Headquarters's, and not a grant to Station `a`.
        let pair = Pair::new(&[]);
        let client = pair
            .plugins()
            .theater_transport("b-host", &TheaterAccess::Station("b".to_owned()))
            .unwrap();
        let capabilities = client.probe().unwrap();
        assert!(
            !capabilities.run && !capabilities.files && !capabilities.terminal,
            "a Theater's work dialed as Headquarters"
        );
        assert!(
            client
                .run(&RunSpec {
                    argv: vec!["echo".to_owned(), "never".to_owned()],
                    ..RunSpec::default()
                })
                .is_err(),
            "a Theater ran a command with the repair key's grant"
        );
        // A repair of the same host, dialed with the repair key, is what the default grant is for.
        let repair = pair
            .plugins()
            .repair_transport("repair-b", "b")
            .expect("a repair transport");
        let output = repair
            .run(&RunSpec {
                argv: vec!["echo".to_owned(), "repaired".to_owned()],
                ..RunSpec::default()
            })
            .expect("the repair key holds the default grant");
        assert_eq!(String::from_utf8_lossy(&output.stdout.0).trim(), "repaired");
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
    fn a_grant_the_registry_holds_unsigned_gives_a_station_nothing() {
        let pair = Pair::new(&[]);
        // What the Station's own Registry login can write.
        pair.registry
            .put_node_grant_once(&grant("mine", &NEEDS))
            .unwrap();
        pair.b_trust.refresh().unwrap();
        let client = pair
            .plugins()
            .theater_transport("b-host", &TheaterAccess::Station("b".to_owned()))
            .unwrap();
        assert!(
            !client.probe().unwrap().run,
            "an unsigned grant was believed"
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
        let registry: Arc<dyn RegistryBackend> =
            Arc::new(FileRegistry::builder(registry_dir.path()).build());
        let authority = Authority::new();
        let gateway = authority.gateway();
        let (a_sealer, b_sealer) = (
            Arc::new(authority.station("a", false)),
            Arc::new(authority.station("b", false)),
        );
        let (a_id, b_id) = (
            key::id(a_state.path()).unwrap(),
            key::id(b_state.path()).unwrap(),
        );
        // `b` listens nowhere and publishes no endpoint: it dials `a`.
        registry
            .publish_station_node(
                &seal(
                    StationNode::unsigned("b", b_id.to_string(), Vec::new(), "ai6", "1", 1.0),
                    &*b_sealer,
                    now(),
                )
                .unwrap(),
            )
            .unwrap();
        registry
            .publish_station_node(
                &seal(
                    StationNode::unsigned("a", a_id.to_string(), Vec::new(), "ai6", "1", 1.0),
                    &*a_sealer,
                    now(),
                )
                .unwrap(),
            )
            .unwrap();
        // Each node lets the other Station in: `b` takes `a`'s commands, `a` takes `b`'s link.
        registry
            .put_node_grant_once(&seal(grant("a-on-b", &NEEDS), &gateway, now()).unwrap())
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
        registry
            .put_node_grant_once(&seal(reverse, &gateway, now()).unwrap())
            .unwrap();
        let trust = |station: &str, state: &std::path::Path, sealer: &Arc<StationSealer>| {
            let trust = Trust::new(TrustConfig::new(
                state,
                station,
                source(&registry, &authority, Some(Arc::clone(sealer))),
            ));
            trust.refresh().unwrap();
            trust
        };
        let (a_trust, b_trust) = (
            trust("a", a_state.path(), &a_sealer),
            trust("b", b_state.path(), &b_sealer),
        );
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
            .with_life(Duration::from_millis(100))
            .checked_by(Arc::new(TrustChecker(authority.trust())));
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

    /// `b`'s node listens nowhere and dials `a`: each node lets the other's link in on its signed
    /// record alone. `a`'s Theater of `b` rides that link and still gets no programs, files or
    /// terminal, and is told the grant to make.
    #[test]
    fn over_the_link_a_node_dials_a_theater_gets_nothing_without_a_grant() {
        use ai6::station::node::dial::{Dialer, targets};
        use ai6::station::node::theater::NodeLinks;

        let registry_dir = tempfile::tempdir().unwrap();
        let (a_state, b_state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let registry: Arc<dyn RegistryBackend> =
            Arc::new(FileRegistry::builder(registry_dir.path()).build());
        let authority = Authority::new();
        let (a_sealer, b_sealer) = (
            Arc::new(authority.station("a", true)),
            Arc::new(authority.station("b", false)),
        );
        let trust = |station: &str, state: &std::path::Path, sealer: &Arc<StationSealer>| {
            Trust::new(TrustConfig::new(
                state,
                station,
                source(&registry, &authority, Some(Arc::clone(sealer))),
            ))
        };
        let (a_trust, b_trust) = (
            trust("a", a_state.path(), &a_sealer),
            trust("b", b_state.path(), &b_sealer),
        );
        let mut a_limits = NodeLimits::default();
        a_limits.listen = vec!["tcp://127.0.0.1:0".to_owned()];
        let a = start(NodeParts::new(
            a_state.path(),
            a_limits,
            a_trust.clone(),
            a_trust.clone(),
        ))
        .unwrap();
        let b_limits = NodeLimits::default();
        assert!(b_limits.listen.is_empty(), "the default node listens");
        let dial = vec!["a".to_owned()];
        assert_eq!(b_limits.dial, ["gateway"], "the default dial");
        let b = start(NodeParts::new(
            b_state.path(),
            b_limits,
            b_trust.clone(),
            b_trust.clone(),
        ))
        .unwrap();
        let a_repair = key::repair_id(a_state.path()).unwrap().to_string();
        for (station, id, endpoints, sealer, repair) in [
            (
                "a",
                a.id().to_string(),
                a.endpoints().to_vec(),
                &a_sealer,
                Some(a_repair),
            ),
            ("b", b.id().to_string(), Vec::new(), &b_sealer, None),
        ] {
            let mut record = StationNode::unsigned(station, id, endpoints, "ai6", "1", 1.0);
            if let Some(repair) = repair {
                record = record.repairing(repair);
            }
            registry
                .publish_station_node(&seal(record, &**sealer, now()).unwrap())
                .unwrap();
        }
        registry.elect("a", Duration::from_secs(600)).unwrap();
        a_trust.refresh().unwrap();
        b_trust.refresh().unwrap();

        let wanted = targets(&b_trust.current().unwrap(), &dial, "b");
        assert_eq!(wanted.len(), 1, "`a` was found as {wanted:?}");
        assert_eq!(wanted[0].peer, a.id());
        let mut dialer = Dialer::new(Arc::clone(b.node()));
        dialer.follow(&wanted);
        let b_id = b.id();
        let began = std::time::Instant::now();
        while a.node().peer(&b_id).is_none() {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "the link b dials by default was not let in"
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        let links = NodeLinks::default();
        links.set(Arc::clone(a.node()));
        let nodes = RegistryNodes::new(Arc::clone(&registry), "a", a_state.path())
            .with_life(Duration::from_millis(100))
            .checked_by(Arc::new(TrustChecker(authority.trust())));
        let client = Plugins::scan(&[])
            .station_nodes(Arc::new(nodes.through(links)))
            .theater_transport("b-host", &TheaterAccess::Station("b".to_owned()))
            .unwrap();
        let capabilities = client.probe().unwrap();
        assert!(
            !capabilities.run && !capabilities.files && !capabilities.terminal,
            "a Theater's work over the link b dialed got {capabilities:?}"
        );
        let notes = capabilities.notes.join("\n");
        assert!(
            notes.contains("ai6 theater grant") && notes.contains("station:a"),
            "the note names the grant to make: {notes}"
        );
        assert!(
            client
                .run(&RunSpec {
                    argv: vec!["echo".to_owned(), "never".to_owned()],
                    ..RunSpec::default()
                })
                .is_err(),
            "a command ran over the link b dialed with no grant to station:a"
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
        fn repair_key_file(&self) -> std::path::PathBuf {
            self.inner.repair_key_file()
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
        fn station_of(&self, node: &str) -> Result<Option<String>, String> {
            self.inner.station_of(node)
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
