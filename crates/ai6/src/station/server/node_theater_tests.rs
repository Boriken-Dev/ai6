//! A whole Mission Run on a Theater reached through a Bohío node: one that is no Station's, served for real on
//! loopback, and the one a Station makes for a Theater's loaded sources. The harness stays on the Station and works on
//! the Theater with its tools until it is done, and a person confirms the Mission.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use bohio::config::{ListenConfig, NodeConfig};
use bohio::listen;
use bohio::node::{MemoryGrants, MemoryKeys, Node};
use bohio::policy::{Grant, Permission};
use cabuya::auth::Method;
use coqui_peer::PeerId;

use super::test_support::*;
use super::*;
use crate::RegistryBackend;
use crate::directorates::registry::store::FileRegistry;
use crate::private_file::open_link_key;
use crate::station::node::key;
use crate::station::node::theater::RegistryNodes;

/// A machine that runs a Bohío node and no Station.
struct Machine {
    endpoint: String,
    id: PeerId,
    stop: Arc<AtomicBool>,
    serving: Option<JoinHandle<()>>,
    _home: tempfile::TempDir,
}

impl Machine {
    /// Serves `peer` what a Theater needs, and nothing more.
    fn serving(peer: PeerId) -> Self {
        let home = tempfile::tempdir().unwrap();
        let identity = open_link_key(&home.path().join("node.key"), Method::DEFAULT).unwrap();
        let id = identity.peer_id();
        let config = NodeConfig::default();
        let entry = ListenConfig {
            endpoint: "tcp://127.0.0.1:0".to_owned(),
            ..ListenConfig::default()
        };
        let listening = listen::bind(&entry, &config.link.settings(), None).unwrap();
        let endpoint = listening.address().to_string();
        let (keys, grants) = (MemoryKeys::new(), MemoryGrants::new());
        keys.accept(peer);
        let needs = [
            Permission::Info,
            Permission::FsRead,
            Permission::FsWrite,
            Permission::Exec,
            Permission::Shell,
        ];
        grants.set(peer, Grant::allowing(needs).with_fs_roots(["/"]));
        let node = Node::new(config, identity, Arc::new(keys), Arc::new(grants))
            .unwrap()
            .with_path(std::env::var_os("PATH").unwrap_or_default());
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let serving = std::thread::spawn(move || {
            node.serve_listening(&listening, &stopping).unwrap();
        });
        Self {
            endpoint,
            id,
            stop,
            serving: Some(serving),
            _home: home,
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(serving) = self.serving.take() {
            let _ = serving.join();
        }
    }
}

/// A Mission of Operation `G` on Theater `box`, reached by `access`, from its start until it is done.
async fn a_mission_is_done_on(access: impl FnOnce(PeerId) -> TheaterAccess, libraries: &[PathBuf]) {
    let root = tempfile::tempdir().unwrap();
    let there = tempfile::tempdir().unwrap();
    let work = there.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let mut state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-drip\"\n");
    let operation = "[operation.G]\ntheater = \"box\"\n";
    fs::write(root.path().join("operations.toml"), operation).unwrap();
    state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());

    let registry: Arc<dyn RegistryBackend> =
        Arc::new(FileRegistry::builder(root.path().join("nodes")).build());
    let keys = tempfile::tempdir().unwrap();
    let nodes = RegistryNodes::new(Arc::clone(&registry), "a", keys.path());
    let plugins = plugins::Plugins::scan(libraries).station_nodes(Arc::new(nodes));
    let theater = Theater::new("box", access(key::id(keys.path()).unwrap()))
        .workdir(work.display().to_string());
    let mut theaters = Theaters::default();
    theaters.insert(theater).unwrap();
    state.transports = Arc::new(Transports::build(&theaters, &plugins));

    let mission = format!("node-theater-{}", uuid::Uuid::new_v4());
    state
        .missions
        .lock()
        .unwrap()
        .create(
            MissionId::try_new(&mission).unwrap(),
            Some("G".to_owned()),
            "write the file on the box".to_owned(),
            Some("007".to_owned()),
            None,
        )
        .unwrap();
    // The harness says it is done when this test lets it.
    DRIP_HOLDS.lock().unwrap().insert(mission.clone(), 1);
    let _ = start_mission(
        State(state.clone()),
        axum::extract::Path(mission.clone()),
        Json(StartMission {
            working_directory: None,
            initial_context: Vec::new(),
            environment: BTreeMap::from([("AI6_DRIP_HOLD".to_owned(), mission.clone())]),
        }),
    )
    .await
    .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
    let manifest = state.missions.lock().unwrap().operation(&mission).unwrap();
    assert_eq!(manifest.mode, ExecutionMode::RemoteHands);
    assert_eq!(manifest.theater_id.as_deref(), Some("box"));
    let started = RECORDED_STARTS
        .lock()
        .unwrap()
        .iter()
        .find(|request| request.mission_id.as_str() == mission)
        .cloned()
        .expect("the harness was started");

    let tool = |name: &'static str, arguments: serde_json::Value| {
        call_theater_tool(&started.environment, name, arguments)
    };
    let text = "written by the harness\n";
    let (failed, said) = tool(
        "fs_write",
        serde_json::json!({"path": "hello.txt", "content": text}),
    )
    .await;
    assert!(!failed, "{said}");
    assert_eq!(fs::read_to_string(work.join("hello.txt")).unwrap(), text);
    let (failed, said) = tool(
        "exec",
        serde_json::json!({"program": "sh", "args": ["-c", "pwd; cat hello.txt; echo done > made-there"]}),
    )
    .await;
    assert!(
        !failed && said.contains(&*work.to_string_lossy()) && said.contains(text.trim()),
        "{said}"
    );
    assert!(work.join("made-there").exists());

    DRIP_HOLDS.lock().unwrap().remove(&mission);
    wait_for_done(&state, &mission).await;
    let acts = registry
        .list_audit_by_action("station.host.act", 50)
        .unwrap();
    assert!(
        acts.iter().any(|record| record.actor == "station:a"
            && record.target.contains(" theater=box ")
            && record.target.contains("cat hello.txt")),
        "{acts:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mission_runs_to_its_end_on_a_theater_whose_node_is_no_stations() {
    let mut machine = None;
    let access = |station| {
        let served = machine.insert(Machine::serving(station));
        TheaterAccess::Node(crate::NodeAccess::new(
            &served.endpoint,
            served.id.to_string(),
        ))
    };
    a_mission_is_done_on(access, &[]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mission_runs_to_its_end_on_a_theater_over_a_loaded_library() {
    let library =
        crate::test_binaries::built_library("ai6_test_bohio_bench").expect("the bench is built");
    let access = |_| {
        let source = crate::ChosenSettings::new().with("provider", "bench");
        TheaterAccess::Sources(crate::SourcesAccess::new(
            crate::ChosenSettings::from_serde(&serde_json::json!({
                "source": {"desk": source},
                "exec": ["desk"],
                "fs": ["desk"],
            }))
            .unwrap(),
        ))
    };
    a_mission_is_done_on(access, &[library]).await;
}
