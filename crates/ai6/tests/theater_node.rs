//! `access = { node = … }`: a machine whose Bohío node is no Station's, reached directly and
//! through the node of another, with real nodes on loopback.
#![cfg(unix)]

use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use agentic_host::exec::{ReadCount, STDOUT};
use agentic_host::model::ExecStart;
use ai6::RegistryBackend;
use ai6::directorates::m::theaters::{NodeAccess, Theater, TheaterAccess, Theaters};
use ai6::directorates::q::transport::{RunSpec, TransportClient};
use ai6::directorates::registry::store::FileRegistry;
use ai6::private_file::open_link_key;
use ai6::station::node::key;
use ai6::station::node::theater::RegistryNodes;
use ai6::station::plugins::Plugins;
use bohio::config::{ListenConfig, NodeConfig, Span};
use bohio::listen::Listening;
use bohio::node::{MemoryGrants, MemoryKeys, Node};
use bohio::policy::{Grant, Permission};
use cabuya::auth::{Identity, Method};
use coqui_peer::PeerId;

const WAIT: Duration = Duration::from_secs(30);
/// What a Theater needs of the node, and no more.
const NEEDS: [Permission; 5] = [
    Permission::Info,
    Permission::FsRead,
    Permission::FsWrite,
    Permission::Exec,
    Permission::Shell,
];

/// A machine that runs a Bohío node and no Station.
struct Machine {
    home: tempfile::TempDir,
    id: PeerId,
    endpoint: String,
    keys: Arc<MemoryKeys>,
    grants: Arc<MemoryGrants>,
    serving: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

impl Machine {
    fn new() -> Self {
        let mut machine = Self {
            home: tempfile::tempdir().unwrap(),
            id: PeerId::from_bytes([0; 32]),
            endpoint: "tcp://127.0.0.1:0".to_owned(),
            keys: Arc::new(MemoryKeys::new()),
            grants: Arc::new(MemoryGrants::new()),
            serving: None,
        };
        machine.come();
        machine
    }

    /// Serves the node where it last listened, with the key it had.
    fn come(&mut self) {
        let identity = open_link_key(&self.home.path().join("node.key"), Method::DEFAULT).unwrap();
        self.id = identity.peer_id();
        let mut config = NodeConfig::default();
        config.link.recheck = Span(Duration::from_millis(300));
        let settings = config.link.settings();
        let entry = ListenConfig {
            endpoint: self.endpoint.clone(),
            ..ListenConfig::default()
        };
        let (listening, endpoint) = Listening::bind(&entry, &settings).unwrap();
        self.endpoint = endpoint.to_string();
        let node = Node::new(config, identity, self.keys.clone(), self.grants.clone())
            .unwrap()
            .with_path(std::env::var_os("PATH").unwrap_or_default());
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            node.serve_listening(&listening, &stopping).unwrap();
        });
        self.serving = Some((stop, thread));
    }

    /// Ends the node with every link it has.
    fn go(&mut self) {
        if let Some((stop, thread)) = self.serving.take() {
            stop.store(true, Ordering::SeqCst);
            thread.join().unwrap();
        }
    }

    fn grant(&self, peer: PeerId, grant: Grant) {
        self.grants.set(peer, grant);
        self.keys.accept(peer);
    }

    fn take_away(&self, peer: &PeerId) {
        self.grants.remove(peer);
        self.keys.remove(peer);
    }

    fn access(&self) -> NodeAccess {
        NodeAccess::new(&self.endpoint, self.id.to_string())
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.serving.take() {
            stop.store(true, Ordering::SeqCst);
            let _ = thread.join();
        }
    }
}

/// Station `a`, which serves no node and whose Registry names none.
struct Station {
    registry: Arc<dyn RegistryBackend>,
    state: tempfile::TempDir,
    id: PeerId,
    _registry_dir: tempfile::TempDir,
}

impl Station {
    fn new() -> Self {
        let registry_dir = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        Self {
            registry: Arc::new(FileRegistry::builder(registry_dir.path()).build()),
            id: key::id(state.path()).unwrap(),
            state,
            _registry_dir: registry_dir,
        }
    }

    /// The transport of the first of `theaters`, all of which this Station declares.
    fn reach(&self, theaters: &[(&str, NodeAccess)]) -> TransportClient {
        let mut declared = Theaters::default();
        for (id, access) in theaters {
            declared
                .insert(Theater::new(*id, TheaterAccess::Node(access.clone())))
                .unwrap();
        }
        let nodes = RegistryNodes::new(Arc::clone(&self.registry), "a", self.state.path())
            .with_timeout(Duration::from_secs(5))
            .with_life(Duration::from_millis(100));
        Plugins::scan(&[])
            .station_nodes(Arc::new(nodes))
            .theater_transport_among(&declared.find(theaters[0].0).unwrap(), &declared)
            .expect("building a transport contacts no host")
    }
}

fn needs() -> Grant {
    Grant::allowing(NEEDS).with_fs_roots(["/"])
}

/// What lets a peer have the node carry a link to `endpoint`, and nothing else there.
fn carries(endpoint: &str) -> Grant {
    Grant::allowing([Permission::ForwardConnect]).with_connect(endpoint.strip_prefix("tcp://"))
}

fn shell(script: String) -> RunSpec {
    RunSpec {
        argv: vec!["sh".to_owned(), "-c".to_owned(), script],
        ..RunSpec::default()
    }
}

fn says(client: &TransportClient, word: &str) -> Result<String, String> {
    client
        .run(&shell(format!("echo {word}")))
        .map(|output| String::from_utf8_lossy(&output.stdout.0).trim().to_owned())
        .map_err(|error| error.message().to_owned())
}

/// Why the Theater offers nothing.
fn why_not(client: &TransportClient) -> String {
    let capabilities = client.probe().unwrap();
    assert!(
        !capabilities.run && !capabilities.files && !capabilities.terminal,
        "{capabilities:?}"
    );
    capabilities.notes.join("\n")
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < WAIT, "{what} took too long");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .output()
        .is_ok_and(|done| done.status.success())
}

#[test]
fn a_command_runs_on_a_machine_whose_node_is_no_stations_and_is_audited_first() {
    let (station, build) = (Station::new(), Machine::new());
    build.grant(station.id, needs());
    let client = station.reach(&[("build", build.access())]);
    let capabilities = client.probe().unwrap();
    assert!(capabilities.run && capabilities.files && capabilities.terminal);
    assert!(!capabilities.forward, "no forward was granted");
    assert_eq!(capabilities.os.as_deref(), Some(std::env::consts::OS));
    assert_eq!(says(&client, "from-build").unwrap(), "from-build");

    let acts = station
        .registry
        .list_audit_by_action("station.host.act", 50)
        .unwrap();
    assert!(
        acts.iter().any(|record| record.actor == "station:a"
            && record.resource.as_deref() == Some("station:a")
            && record.target.contains("echo from-build")
            && record.target.contains(" theater=build ")),
        "{acts:?}"
    );
}

#[test]
fn a_node_out_of_reach_is_reached_through_the_node_of_another_theater() {
    let (station, far, mut edge) = (Station::new(), Machine::new(), Machine::new());
    far.grant(station.id, needs());
    edge.grant(station.id, carries(&far.endpoint));
    let theaters = [
        ("far", far.access().through("edge")),
        ("edge", edge.access()),
    ];
    let client = station.reach(&theaters);
    assert_eq!(says(&client, "from-far").unwrap(), "from-far");

    // The link is the edge's to carry: with the edge gone there is no other way to the far node.
    edge.go();
    wait_until("the reason that names the edge", || {
        says(&client, "never")
            .expect_err("a command ran with the edge gone")
            .contains("Theater \"edge\"")
    });
    edge.come();
    wait_until("the link through the edge", || {
        says(&client, "again").is_ok_and(|said| said == "again")
    });
}

/// `AI6_TEST_CARRIED_ECHO_BYTES` sets how much each command echoes: 12000000 fills every queue on the way, in both
/// directions. The time and how far each command came are then written out.
#[test]
fn six_commands_at_once_through_a_carrying_node_get_back_all_they_send() {
    let asked = std::env::var("AI6_TEST_CARRIED_ECHO_BYTES").ok();
    let bytes: usize = asked
        .as_deref()
        .map_or(300_000, |bytes| bytes.parse().expect("a number of bytes"));
    let limit = if asked.is_some() { WAIT * 4 } else { WAIT };
    let (station, far, edge) = (Station::new(), Machine::new(), Machine::new());
    far.grant(station.id, needs());
    edge.grant(station.id, carries(&far.endpoint));
    let client = station.reach(&[
        ("far", far.access().through("edge")),
        ("edge", edge.access()),
    ]);
    let host = client.environment().expect("a node is an environment");
    let wanted: Arc<[u8]> = (0..bytes).map(|at| (at % 251) as u8).collect();

    // The threads are not joined: one that waits for ever must not keep the test from telling.
    let (done, ended) = mpsc::channel();
    let mut progress = Vec::new();
    let began = Instant::now();
    for _ in 0..6 {
        let program = host.start(ExecStart::argv(["cat"]).stdin(true)).unwrap();
        let program = Arc::new(program);
        let so_far = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
        progress.push(Arc::clone(&so_far));
        let (input, sent, all) = (
            Arc::clone(&program),
            Arc::clone(&so_far),
            Arc::clone(&wanted),
        );
        std::thread::spawn(move || {
            for part in all.chunks(60_000) {
                assert_eq!(input.write(part).unwrap(), part.len() as u64);
                sent.0.fetch_add(part.len(), Ordering::Relaxed);
            }
            input.close_input().unwrap();
        });
        let (done, all) = (done.clone(), Arc::clone(&wanted));
        std::thread::spawn(move || {
            let (mut back, mut room) = (Vec::with_capacity(all.len()), vec![0; 64 * 1024]);
            loop {
                match ReadCount::of_exec(program.read(STDOUT, &mut room, 1_000).unwrap()) {
                    ReadCount::Bytes(count) => {
                        back.extend_from_slice(&room[..count]);
                        so_far.1.fetch_add(count, Ordering::Relaxed);
                    }
                    ReadCount::Nothing => {}
                    _ => break,
                }
            }
            let _ = done.send((began.elapsed(), back == *all));
        });
    }
    let mut times = Vec::new();
    while times.len() < progress.len() {
        let Ok((took, whole)) = ended.recv_timeout(limit.saturating_sub(began.elapsed())) else {
            break;
        };
        assert!(whole, "a command got back something else than it sent");
        times.push(took);
    }
    let came: Vec<_> = progress
        .iter()
        .map(|one| (one.0.load(Ordering::Relaxed), one.1.load(Ordering::Relaxed)))
        .collect();
    let told = format!("{bytes} bytes each, ended after {times:?}, (sent, got back) {came:?}");
    // Past the harness's capture: with a link that stands still, the nodes' own ending may hang too.
    if asked.is_some() || times.len() < progress.len() {
        let _ = writeln!(std::io::stderr(), "{told}");
    }
    assert_eq!(times.len(), progress.len(), "{told}");
    assert_eq!(says(&client, "still").unwrap(), "still");
}

#[test]
fn a_node_that_may_not_carry_the_link_is_named_with_the_grant_it_needs() {
    let (station, far, edge) = (Station::new(), Machine::new(), Machine::new());
    far.grant(station.id, needs());
    // Everything a Theater there needs, and still no link to another machine.
    edge.grant(station.id, needs());
    let theaters = [
        ("far", far.access().through("edge")),
        ("edge", edge.access()),
    ];
    let why = why_not(&station.reach(&theaters));
    assert!(
        why.contains("Theater \"edge\"") && why.contains("`forward.connect`"),
        "{why}"
    );
    // A node that does not know this Station at all is not taken for the far one's refusal.
    edge.take_away(&station.id);
    let why = why_not(&station.reach(&theaters));
    assert!(
        why.contains("the node of Theater \"edge\"") && why.contains("does not accept"),
        "{why}"
    );
}

#[test]
fn a_node_that_proves_another_id_is_refused_directly_and_through_another() {
    let (station, far, edge) = (Station::new(), Machine::new(), Machine::new());
    far.grant(station.id, needs());
    edge.grant(station.id, carries(&far.endpoint));
    let marker = far.home.path().join("ran");
    let touch = || shell(format!("touch {}", marker.display()));
    // The far node's address with the edge's id: the id is asked of the one at the far end.
    let wrong = NodeAccess::new(&far.endpoint, edge.id.to_string());
    for theaters in [
        vec![("far", wrong.clone())],
        vec![
            ("far", wrong.clone().through("edge")),
            ("edge", edge.access()),
        ],
    ] {
        let client = station.reach(&theaters);
        assert!(client.run(&touch()).is_err(), "a wrong id was accepted");
        let why = why_not(&client);
        assert!(
            why.contains(&edge.id.to_string()) && why.contains("not trusted"),
            "the reason names the id asked for: {why}"
        );
    }
    assert!(!marker.exists(), "a command ran on a node with another id");
    // The same node with its own id runs it.
    let client = station.reach(&[("far", far.access())]);
    client.run(&touch()).unwrap();
    assert!(marker.exists());
}

#[test]
fn a_grant_taken_away_ends_a_running_command_and_leaves_the_theater_unreachable_saying_so() {
    let (station, far, edge) = (Station::new(), Machine::new(), Machine::new());
    far.grant(station.id, needs());
    edge.grant(station.id, carries(&far.endpoint));
    for theaters in [
        vec![("far", far.access())],
        vec![
            ("far", far.access().through("edge")),
            ("edge", edge.access()),
        ],
    ] {
        far.grant(station.id, needs());
        let client = Arc::new(station.reach(&theaters));
        let pid_file = far.home.path().join("pid");
        let _ = std::fs::remove_file(&pid_file);
        let running = {
            let (client, script) = (
                Arc::clone(&client),
                format!("echo $$ > {}; exec sleep 120", pid_file.display()),
            );
            std::thread::spawn(move || client.run(&shell(script)).map(|output| output.code))
        };
        let pid = || -> Option<u32> { read(&pid_file)?.trim().parse().ok() };
        wait_until("the command", || pid().is_some());
        let pid = pid().unwrap();
        assert!(alive(pid), "the command is not running to begin with");

        far.take_away(&station.id);
        wait_until("the end of the call", || running.is_finished());
        assert!(
            !matches!(running.join().unwrap(), Ok(Some(0))),
            "a command cut short was said to have succeeded"
        );
        wait_until("the end of the process", || !alive(pid));
        // A look in the moment the link ends may only learn that it is down; the next one asks the node again.
        wait_until("the reason that names the key to approve", || {
            let why = why_not(&client);
            why.contains("bohio peer approve") && why.contains(&station.id.to_string())
        });
        assert!(says(&client, "never").is_err());
    }
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

#[test]
fn a_node_that_went_away_is_used_again_when_it_is_back() {
    let (station, mut build) = (Station::new(), Machine::new());
    build.grant(station.id, needs());
    let client = station.reach(&[("build", build.access())]);
    assert_eq!(says(&client, "first").unwrap(), "first");
    build.go();
    assert!(says(&client, "never").is_err());
    let why = why_not(&client);
    assert!(
        !why.contains("bohio peer approve"),
        "a node that is away was said to wait for a grant: {why}"
    );
    build.come();
    wait_until("the node's return", || {
        says(&client, "back").is_ok_and(|said| said == "back")
    });
}

/// Station `station`'s node record in the Registry: its node and the key its repairs dial with.
fn publish(on: &Station, station: &str, node: &PeerId, repair: &str) {
    use ai6::directorates::registry::node_grants::{NodeGrantStore as _, StationNode};
    on.registry
        .publish_station_node(
            &StationNode::unsigned(station, node.to_string(), Vec::new(), "ai6", "1", 10.0)
                .repairing(repair),
        )
        .unwrap();
}

#[test]
fn a_stations_host_named_by_its_nodes_address_is_not_opened_and_the_station_form_is_named() {
    let (station, other) = (Station::new(), Machine::new());
    other.grant(station.id, needs());
    let upper = NodeAccess::new(
        &other.endpoint,
        format!("sha256:{}", other.id.to_string()[7..].to_uppercase()),
    );
    let client = station.reach(&[("b-host", other.access())]);
    assert_eq!(
        says(&client, "before").unwrap(),
        "before",
        "no Station's yet"
    );

    // By the node's id, in letters of either case, and by the key its repairs dial with.
    let unrelated = Machine::new();
    for (node, repair) in [
        (other.id, String::new()),
        (unrelated.id, other.id.to_string()),
    ] {
        publish(&station, "b", &node, &repair);
        for access in [other.access(), upper.clone()] {
            let client = station.reach(&[("b-host", access)]);
            assert!(client.run(&shell("true".to_owned())).is_err());
            let why = why_not(&client);
            assert!(
                why.contains("Theater \"b-host\"") && why.contains("access = { station = \"b\" }"),
                "{why}"
            );
        }
    }
    // One that is open is closed once the Station's record is there.
    wait_until("the refusal of the open Theater", || {
        says(&client, "after").is_err_and(|why| why.contains("Station \"b\""))
    });
}

#[test]
fn a_stations_node_carries_no_link_for_a_theater_that_names_it_by_address() {
    let (station, far, edge) = (Station::new(), Machine::new(), Machine::new());
    far.grant(station.id, needs());
    edge.grant(station.id, carries(&far.endpoint));
    publish(&station, "b", &edge.id, "");
    let why = why_not(&station.reach(&[
        ("far", far.access().through("edge")),
        ("edge", edge.access()),
    ]));
    assert!(
        why.contains("Theater \"edge\"") && why.contains("access = { station = \"b\" }"),
        "{why}"
    );
}

#[test]
fn this_stations_own_node_is_not_a_theater_by_its_address() {
    let (station, machine) = (Station::new(), Machine::new());
    let own = NodeAccess::new(&machine.endpoint, station.id.to_string());
    let why = why_not(&station.reach(&[("me", own)]));
    assert!(
        why.contains("this Station") && why.contains("`local`"),
        "{why}"
    );
}

#[test]
fn a_node_record_that_does_not_read_keeps_the_theater_closed_and_says_which() {
    use ai6::directorates::registry::factors::FactorChange;
    let (station, build) = (Station::new(), Machine::new());
    build.grant(station.id, needs());
    station
        .registry
        .factor_update("station_nodes", "b", &mut |_| {
            Ok(FactorChange::Put("{".to_owned()))
        })
        .unwrap();
    let client = station.reach(&[("build", build.access())]);
    let why = why_not(&client);
    assert!(
        why.contains("not opened") && why.contains("Station \"b\""),
        "{why}"
    );
}
