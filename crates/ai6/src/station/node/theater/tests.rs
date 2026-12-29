use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

/// An audit log in memory that can go dark.
#[derive(Default)]
struct Memory {
    held: Mutex<Vec<AuditRecord>>,
    dark: AtomicBool,
}

impl AuditSink for Memory {
    fn record(&self, record: &AuditRecord) -> io::Result<()> {
        if self.dark.load(Ordering::SeqCst) {
            return Err(io::Error::other("the Registry is dark"));
        }
        self.held.lock().unwrap().push(record.clone());
        Ok(())
    }
}

/// What the Registry would say of Station `b`, and a log of the acts.
struct Fake {
    state: PathBuf,
    sink: Arc<Memory>,
    address: Result<NodeAddress, String>,
    /// Whose node the id a Theater's record names is.
    whose: Result<Option<String>, String>,
}

impl StationNodes for Fake {
    fn own(&self) -> &str {
        "a"
    }

    fn key_file(&self) -> PathBuf {
        crate::station::node::key::path(&self.state)
    }

    fn repair_key_file(&self) -> PathBuf {
        crate::station::node::key::repair_path(&self.state)
    }

    fn timeout(&self) -> Duration {
        Duration::from_millis(200)
    }

    fn life(&self) -> Duration {
        Duration::from_secs(30)
    }

    fn address(&self, _station: &str) -> Result<NodeAddress, String> {
        self.address.clone()
    }

    fn station_of(&self, _node: &str) -> Result<Option<String>, String> {
        self.whose.clone()
    }

    fn sink(&self) -> Arc<dyn AuditSink> {
        self.sink.clone()
    }
}

fn host(address: Result<NodeAddress, String>) -> (StationHost, Arc<Memory>, tempfile::TempDir) {
    let state = tempfile::tempdir().unwrap();
    let sink = Arc::new(Memory::default());
    let nodes = Fake {
        state: state.path().to_owned(),
        sink: sink.clone(),
        address,
        whose: Ok(None),
    };
    let host = StationHost::new("b", Arc::new(nodes), Duration::from_secs(30));
    (host, sink, state)
}

/// A node id that parses and answers nothing: the endpoint is one nothing can answer at.
fn nowhere() -> Result<NodeAddress, String> {
    Ok(NodeAddress {
        endpoint: Some("tcp://127.0.0.1:0".to_owned()),
        node_id: format!("sha256:{}", "ab".repeat(32)),
        program: None,
        config: None,
    })
}

#[test]
fn a_command_whose_record_cannot_be_written_is_not_run() {
    let (host, sink, _state) = host(nowhere());
    sink.dark.store(true, Ordering::SeqCst);
    let Err(refused) = host.start(ExecStart::argv(["rm", "-rf", "scratch"])) else {
        panic!("a command ran with no record of it");
    };
    assert!(
        refused
            .message()
            .contains("audit record could not be written"),
        "{}",
        refused.message()
    );
    assert!(sink.held.lock().unwrap().is_empty());

    sink.dark.store(false, Ordering::SeqCst);
    // Nothing answers at the endpoint, so the command fails; its record was written first.
    assert!(
        host.start(ExecStart::argv(["rm", "-rf", "scratch"]))
            .is_err()
    );
    let held = sink.held.lock().unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].actor, "station:a");
    assert_eq!(held[0].resource.as_deref(), Some("station:b"));
    assert!(
        held[0].target.contains("verb=exec argc=3 ")
            && held[0].target.ends_with(r#" argv=["rm","-rf","scratch"]"#),
        "{}",
        held[0].target
    );
}

#[test]
fn a_script_is_audited_with_its_shell_and_text() {
    let (host, sink, _state) = host(nowhere());
    let mut request = ExecStart::default();
    request.shell = Some("sh".to_owned());
    request.script = Some("uptime".to_owned());
    assert!(host.start(request).is_err());
    let held = sink.held.lock().unwrap();
    assert!(
        held[0].target.contains(r#"argv=["sh","uptime"]"#),
        "{}",
        held[0].target
    );
}

#[test]
fn a_station_with_no_verified_node_leaves_its_host_down_saying_why() {
    let (host, sink, _state) = host(Err(
        "Station \"b\" has published no node: it serves none, or has not started it".to_owned(),
    ));
    let info = host.describe().unwrap();
    assert_eq!(info.state, State::Down);
    assert!(
        info.detail
            .as_deref()
            .unwrap_or_default()
            .contains("published no node"),
        "{:?}",
        info.detail
    );
    assert!(host.start(ExecStart::argv(["true"])).is_err());
    assert!(
        sink.held.lock().unwrap().is_empty(),
        "an act on a host that cannot be found was recorded as started"
    );
}

#[test]
fn a_node_that_only_dials_needs_a_link_this_process_holds() {
    let (host, _sink, _state) = host(Ok(NodeAddress {
        endpoint: None,
        node_id: format!("sha256:{}", "cd".repeat(32)),
        program: None,
        config: None,
    }));
    let Err(why) = host.way() else {
        panic!("a way was found to a node that dials and is not held");
    };
    assert!(why.contains("publishes no endpoint"), "{why}");
}
