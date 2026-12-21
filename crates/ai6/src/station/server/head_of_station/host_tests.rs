//! The Station charge acts on its host and on its Theaters, judged by the profile in force and
//! audited first.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use guatiao::library::ProviderError;
use guatiao::{Bytes, Status, ToValue};
use serde_json::Value;

use super::tests::{desk, live_station};
use super::*;
use crate::directorates::m::theaters::{Theater, TheaterAccess};
use crate::directorates::q::terminal::*;
use crate::directorates::q::transport::{
    Capabilities, DirEntry, DirListing, FileData, Output, ReadSpec, RunSpec, Transport, WriteSpec,
};
use crate::directorates::registry::repair_requests::RepairRequestStore as _;
use crate::station::node::audit::ACT_ACTION;
use crate::station::node::host::tests::chosen_for;
use crate::station::transports::Transports;

use host::{HostAct, TerminalAsk};

/// One host: what ran on it, and the files on it.
pub(super) struct Host {
    pub(super) name: String,
    pub(super) ran: Arc<Mutex<Vec<String>>>,
    pub(super) files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

fn failed(what: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_INTERNAL, what)
}

impl Transport for Host {
    fn capabilities(&self) -> Result<Capabilities, ProviderError> {
        Ok(Capabilities {
            terminal: true,
            run: true,
            files: true,
            ..Capabilities::default()
        })
    }

    fn run(&self, spec: &RunSpec) -> Result<Output, ProviderError> {
        self.ran
            .lock()
            .unwrap()
            .push(format!("{}: {}", self.name, spec.argv.join(" ")));
        Ok(Output {
            code: Some(0),
            stdout: Bytes(format!("ran on {}", self.name).into_bytes()),
            ..Output::default()
        })
    }

    fn read_file(&self, spec: &ReadSpec) -> Result<FileData, ProviderError> {
        let files = self.files.lock().unwrap();
        let data = files
            .get(&spec.path)
            .ok_or_else(|| failed("no such file"))?;
        Ok(FileData {
            size: data.len() as u64,
            data: Bytes(data.clone()),
        })
    }

    fn write_file(&self, spec: &WriteSpec) -> Result<(), ProviderError> {
        let mut files = self.files.lock().unwrap();
        let held = files.entry(spec.path.clone()).or_default();
        if !spec.append {
            held.clear();
        }
        held.extend_from_slice(&spec.data.0);
        Ok(())
    }

    fn list_dir(&self, _path: &str) -> Result<DirListing, ProviderError> {
        let files = self.files.lock().unwrap();
        Ok(DirListing {
            entries: files
                .iter()
                .map(|(name, data)| DirEntry {
                    name: name.clone(),
                    kind: "file".to_owned(),
                    size: data.len() as u64,
                })
                .collect(),
        })
    }

    fn open_terminal(
        &self,
        _spec: &Spec,
    ) -> Result<guatiao::library::Object<dyn TerminalRun>, ProviderError> {
        Ok(Shell::default().into_object())
    }
}

/// A terminal that answers what is typed at it.
#[derive(Default)]
struct Shell {
    pending: Mutex<Vec<u8>>,
}

impl TerminalRun for Shell {
    fn pid(&self) -> i64 {
        7
    }

    fn read(&self, dst: &mut [u8], _timeout_ms: i64) -> Result<i64, ProviderError> {
        let mut pending = self.pending.lock().unwrap();
        if pending.is_empty() {
            return Ok(READ_TIMED_OUT);
        }
        let count = pending.len().min(dst.len());
        dst[..count].copy_from_slice(&pending[..count]);
        pending.drain(..count);
        Ok(count as i64)
    }

    fn write(&self, data: &[u8]) -> Result<(), ProviderError> {
        let mut pending = self.pending.lock().unwrap();
        pending.extend_from_slice(b"got: ");
        pending.extend_from_slice(data);
        Ok(())
    }

    fn resize(&self, _rows: i64, _cols: i64) -> Result<(), ProviderError> {
        Ok(())
    }

    fn kill(&self) -> Result<(), ProviderError> {
        Ok(())
    }

    fn exit_status(&self, _timeout_ms: i64) -> Result<guatiao::Value, ProviderError> {
        ExitInfo {
            running: true,
            ..ExitInfo::default()
        }
        .to_value()
        .map_err(|error| failed(&error.to_string()))
    }
}

pub(super) type Ran = Arc<Mutex<Vec<String>>>;

/// The Station of the tests with its own host (`local`) and a Theater `lab`, whose charge runs.
async fn kit(root: &std::path::Path) -> (DaemonState, Ran) {
    let mut state = live_station(root).await;
    let ran = Ran::default();
    let host = |name: &str| {
        Box::new(Host {
            name: name.to_owned(),
            ran: Arc::clone(&ran),
            files: Arc::default(),
        })
    };
    state.transports = Arc::new(
        Transports::none()
            .transport(Theater::new("local", TheaterAccess::Local), host("local"))
            .transport(Theater::new("lab", TheaterAccess::Local), host("lab")),
    );
    (state, ran)
}

/// The JSON a fenced answer holds.
pub(super) fn data(answer: &str) -> Value {
    let (start, end) = (answer.find('{').unwrap(), answer.rfind('}').unwrap());
    serde_json::from_str(&answer[start..=end]).unwrap_or_else(|error| panic!("{error}: {answer}"))
}

pub(super) fn exec(argv: &[&str]) -> HostAct {
    HostAct::Exec {
        argv: argv.iter().map(|word| (*word).to_owned()).collect(),
        cwd: None,
        timeout_ms: None,
    }
}

fn acts(state: &DaemonState) -> Vec<crate::directorates::registry::store::AuditRecord> {
    let mut found = state.intake.list_audit_by_action(ACT_ACTION, 100).unwrap();
    found.retain(|record| record.actor == "charge:station:test");
    found
}

#[tokio::test]
async fn the_charge_runs_a_command_and_reads_and_writes_a_file_on_its_host_and_on_a_theater() {
    let root = tempfile::tempdir().unwrap();
    let (state, ran) = kit(root.path()).await;
    let desk = desk(&state);
    for target in ["local", "lab"] {
        let done = desk
            .host_act(target, &exec(&["uname", "-a"]), "", None)
            .unwrap();
        let done = data(&done);
        assert_eq!(done["outcome"], "ran", "{target}: {done}");
        assert_eq!(done["stdout"], format!("ran on {target}"));
        let write = HostAct::Write {
            path: "/srv/note.txt".to_owned(),
            text: "kept working".to_owned(),
            append: false,
            create_dirs: true,
        };
        let wrote = data(&desk.host_act(target, &write, "", None).unwrap());
        assert_eq!(
            (wrote["outcome"].as_str(), wrote["bytes"].as_u64()),
            (Some("wrote"), Some(12))
        );
        let read = HostAct::Read {
            path: "/srv/note.txt".to_owned(),
            offset: None,
            limit: None,
        };
        let read = data(&desk.host_act(target, &read, "", None).unwrap());
        assert_eq!(read["outcome"], "read");
        assert_eq!(read["text"], "kept working");
        assert_eq!(read["truncated"], false);
        let list = HostAct::List {
            path: "/srv".to_owned(),
        };
        let listed = data(&desk.host_act(target, &list, "", None).unwrap());
        assert_eq!(listed["entries"][0]["name"], "/srv/note.txt");
    }
    assert_eq!(
        *ran.lock().unwrap(),
        ["local: uname -a".to_owned(), "lab: uname -a".to_owned()]
    );
    // Eight acts, each audited as the Station's charge; the Theater's are marked.
    let found = acts(&state);
    assert_eq!(found.len(), 8, "{found:?}");
    assert!(
        found
            .iter()
            .all(|record| record.resource.as_deref() == Some("station:test"))
    );
    let on_lab = found
        .iter()
        .filter(|r| r.target.contains(" theater=lab"))
        .count();
    assert_eq!(on_lab, 4, "{found:?}");
    let write = found
        .iter()
        .find(|r| r.target.contains("verb=write"))
        .unwrap();
    assert!(
        write.target.contains("bytes=12") && write.target.contains("sha256="),
        "{write:?}"
    );
    assert!(!write.target.contains("kept working"), "{write:?}");
    assert!(state.intake.repair_requests().unwrap().is_empty());
}

#[tokio::test]
async fn a_target_the_station_does_not_manage_answers_unknown_and_nothing_runs() {
    let root = tempfile::tempdir().unwrap();
    let (state, ran) = kit(root.path()).await;
    let desk = desk(&state);
    // A Theater of another Station is not in this Station's roster, so it is not one of its own.
    for target in ["elsewhere", "other-station-theater", "LOCAL"] {
        let error = desk.host_act(target, &exec(&["id"]), "", None).unwrap_err();
        assert!(error.contains("unknown target"), "{target}: {error}");
    }
    assert!(ran.lock().unwrap().is_empty());
    assert!(acts(&state).is_empty(), "nothing was audited or acted");
    assert!(state.intake.repair_requests().unwrap().is_empty());
}

#[tokio::test]
async fn a_profile_that_holds_exec_files_a_request_and_runs_it_once_a_person_approves() {
    let root = tempfile::tempdir().unwrap();
    let (state, ran) = kit(root.path()).await;
    state.config.set_effective_policy(chosen_for(
        "host",
        &["read", "list"],
        &["exec", "read", "list", "write"],
    ));
    let desk = desk(&state);
    // Exec waits for a person; the terminal is not one the profile allows.
    let waiting = desk
        .host_act(
            "lab",
            &exec(&["systemctl", "restart", "cache"]),
            "the cache is stuck",
            None,
        )
        .unwrap();
    let waiting = data(&waiting);
    assert_eq!(waiting["outcome"], "waiting", "{waiting}");
    assert!(
        waiting["rule"]
            .as_str()
            .unwrap()
            .contains("host.unattended"),
        "{waiting}"
    );
    assert!(ran.lock().unwrap().is_empty(), "held, not run");
    let filed = state.intake.repair_requests().unwrap();
    assert_eq!(filed.len(), 1);
    assert_eq!(
        (
            filed[0].verb.as_str(),
            filed[0].station.as_str(),
            filed[0].asked_by.as_str()
        ),
        ("exec", "test", "charge:station:test")
    );
    assert_eq!(filed[0].args[0], "target=lab");
    assert!(acts(&state).is_empty(), "a held act is not an act yet");
    // Held without a reason is refused: a person must be told why.
    assert!(
        desk.host_act("local", &exec(&["reboot"]), "", None)
            .is_err_and(|e| e.contains("say why"))
    );

    let id = filed[0].id.clone();
    state
        .intake
        .decide_repair_request(
            &id,
            "person:ana",
            true,
            None,
            crate::station::node::local::unix_now(),
        )
        .unwrap();
    let ran_once = desk
        .host_act(
            "lab",
            &exec(&["systemctl", "restart", "cache"]),
            "",
            Some(&id),
        )
        .unwrap();
    assert_eq!(data(&ran_once)["outcome"], "ran");
    assert_eq!(ran.lock().unwrap().len(), 1);
    assert_eq!(acts(&state).len(), 1);
    // The approval covered exactly those arguments, once.
    let again = desk
        .host_act(
            "lab",
            &exec(&["systemctl", "restart", "cache"]),
            "",
            Some(&id),
        )
        .unwrap();
    assert_eq!(data(&again)["outcome"], "refused");
    let other = desk
        .host_act("lab", &exec(&["rm", "-rf", "/"]), "", Some(&id))
        .unwrap();
    assert_eq!(data(&other)["outcome"], "refused");
    assert_eq!(ran.lock().unwrap().len(), 1);

    let terminal = HostAct::Terminal {
        ask: TerminalAsk::Close,
        wait_ms: None,
    };
    let refused = data(&desk.host_act("lab", &terminal, "", None).unwrap());
    assert_eq!(refused["outcome"], "refused");
    let reason = refused["reason"].as_str().unwrap();
    assert!(
        reason.contains("careful") && reason.contains("host.permitted"),
        "{reason}"
    );
}

#[tokio::test]
async fn a_terminal_is_opened_typed_at_read_and_closed() {
    let root = tempfile::tempdir().unwrap();
    let (state, _ran) = kit(root.path()).await;
    let desk = desk(&state);
    let terminal = |ask| HostAct::Terminal {
        ask,
        wait_ms: Some(10),
    };
    assert!(
        desk.host_act("lab", &terminal(TerminalAsk::Read), "", None)
            .is_err_and(|e| e.contains("no terminal is open"))
    );
    let open = data(
        &desk
            .host_act(
                "lab",
                &terminal(TerminalAsk::Open {
                    argv: vec!["sh".to_owned()],
                    cwd: None,
                }),
                "",
                None,
            )
            .unwrap(),
    );
    assert_eq!(
        (open["outcome"].as_str(), open["running"].as_bool()),
        (Some("terminal"), Some(true))
    );
    let sent = data(
        &desk
            .host_act(
                "lab",
                &terminal(TerminalAsk::Send {
                    input: "df -h\n".to_owned(),
                }),
                "",
                None,
            )
            .unwrap(),
    );
    assert!(
        sent["output"].as_str().unwrap().contains("got: df -h"),
        "{sent}"
    );
    let quiet = data(
        &desk
            .host_act("lab", &terminal(TerminalAsk::Read), "", None)
            .unwrap(),
    );
    assert_eq!(quiet["output"], "");
    let closed = data(
        &desk
            .host_act("lab", &terminal(TerminalAsk::Close), "", None)
            .unwrap(),
    );
    assert_eq!(closed["running"], false);
    assert!(
        desk.host_act("lab", &terminal(TerminalAsk::Read), "", None)
            .is_err()
    );
    // Every call was an audited act.
    assert_eq!(acts(&state).len(), 6);
}

#[tokio::test]
async fn once_another_station_runs_the_charge_the_host_tools_refuse() {
    let root = tempfile::tempdir().unwrap();
    let (state, ran) = kit(root.path()).await;
    let desk = desk(&state);
    super::super::charges::close_all(&state).await;
    let error = desk
        .host_act("local", &exec(&["id"]), "", None)
        .unwrap_err();
    assert!(error.contains("no longer runs"), "{error}");
    assert!(ran.lock().unwrap().is_empty());
}
