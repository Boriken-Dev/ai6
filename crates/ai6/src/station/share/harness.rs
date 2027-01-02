//! Two Stations' worth of machinery in one test: nodes on loopback that answer by grants a test
//! sets, and the Stations that reach them.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use bohio::config::{ListenConfig, NodeConfig};
use bohio::listen;
use bohio::node::{MemoryGrants, MemoryKeys, Node};
use bohio::policy::Grant;
use cabuya::auth::Method;
use coqui_peer::PeerId;

use crate::directorates::registry::store::AuditRecord;
use crate::station::node::audit::AuditSink;
use crate::station::node::theater::{NodeAddress, StationNodes};

/// A machine that runs a Bohío node.
pub(crate) struct Host {
    _home: tempfile::TempDir,
    pub(crate) id: PeerId,
    pub(crate) endpoint: String,
    keys: Arc<MemoryKeys>,
    grants: Arc<MemoryGrants>,
    serving: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

impl Host {
    pub(crate) fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let identity =
            crate::private_file::open_link_key(&home.path().join("node.key"), Method::DEFAULT)
                .unwrap();
        let id = identity.peer_id();
        let keys = Arc::new(MemoryKeys::new());
        let grants = Arc::new(MemoryGrants::new());
        let config = NodeConfig::default();
        let settings = config.link.settings();
        let entry = ListenConfig {
            endpoint: "tcp://127.0.0.1:0".to_owned(),
            ..ListenConfig::default()
        };
        let listening = listen::bind(&entry, &settings, None).unwrap();
        let endpoint = listening.address().to_string();
        let node = Node::new(config, identity, keys.clone(), grants.clone())
            .unwrap()
            .with_path(std::env::var_os("PATH").unwrap_or_default());
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            node.serve_listening(&listening, &stopping).unwrap();
        });
        Self {
            _home: home,
            id,
            endpoint,
            keys,
            grants,
            serving: Some((stop, thread)),
        }
    }

    /// The node answers `peer` by `grant`.
    pub(crate) fn grant(&self, peer: PeerId, grant: Grant) {
        self.grants.set(peer, grant);
        self.keys.accept(peer);
    }

    /// The node is gone, with every link it had.
    pub(crate) fn go(&mut self) {
        if let Some((stop, thread)) = self.serving.take() {
            stop.store(true, Ordering::SeqCst);
            thread.join().unwrap();
        }
    }

    pub(crate) fn address(&self) -> NodeAddress {
        NodeAddress {
            endpoint: Some(self.endpoint.clone()),
            node_id: self.id.to_string(),
            program: None,
            config: None,
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.go();
    }
}

#[derive(Default)]
struct Audit;

impl AuditSink for Audit {
    fn record(&self, _record: &AuditRecord) -> io::Result<()> {
        Ok(())
    }
}

/// What Station `own` finds of the other Stations' nodes: each as its record would say, or why not.
pub(crate) struct Fleet {
    own: String,
    state: tempfile::TempDir,
    nodes: Mutex<BTreeMap<String, Result<NodeAddress, String>>>,
}

impl Fleet {
    pub(crate) fn new(own: &str) -> Arc<Self> {
        Arc::new(Self {
            own: own.to_owned(),
            state: tempfile::tempdir().unwrap(),
            nodes: Mutex::new(BTreeMap::new()),
        })
    }

    /// This Station's node id, which the others' nodes grant by.
    pub(crate) fn id(&self) -> PeerId {
        crate::station::node::key::id(self.state.path()).unwrap()
    }

    /// Station `station`'s node is `found`.
    pub(crate) fn knows(&self, station: &str, found: Result<NodeAddress, String>) {
        self.nodes.lock().unwrap().insert(station.to_owned(), found);
    }
}

impl StationNodes for Fleet {
    fn own(&self) -> &str {
        &self.own
    }

    fn key_file(&self) -> PathBuf {
        crate::station::node::key::path(self.state.path())
    }

    fn repair_key_file(&self) -> PathBuf {
        crate::station::node::key::repair_path(self.state.path())
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(10)
    }

    fn life(&self) -> Duration {
        Duration::from_millis(100)
    }

    fn address(&self, station: &str) -> Result<NodeAddress, String> {
        self.nodes
            .lock()
            .unwrap()
            .get(station)
            .cloned()
            .unwrap_or_else(|| Err(format!("Station {station:?} published no node")))
    }

    fn station_of(&self, _node: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn sink(&self) -> Arc<dyn AuditSink> {
        Arc::new(Audit)
    }
}

/// The `ai6` a Git starts to reach another Station.
pub(crate) fn program() -> String {
    crate::test_binaries::beside("ai6", "cargo build -p ai6 --features ai6/cli")
        .to_string_lossy()
        .into_owned()
}

/// Runs `git args` in `dir`, as a person named `t`.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let output = git_output(dir, args, &[]);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `git args` in `dir`, with `env` besides, whatever it answers.
pub(crate) fn git_output(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("GIT_TERMINAL_PROMPT", "0");
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().unwrap()
}

/// A repository in `dir` on `main` with one commit holding `file`, and another that no remote
/// has, holding `unpushed`.
pub(crate) fn repository(dir: &Path, file: &str, unpushed: &str) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(dir.join(file), "first\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "--quiet", "-m", "first"]);
    std::fs::write(dir.join(unpushed), "not pushed anywhere\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "--quiet", "-m", "unpushed"]);
}
