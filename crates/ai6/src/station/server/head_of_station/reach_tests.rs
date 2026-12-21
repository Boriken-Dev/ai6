//! M reads, writes and runs commands on another Station's host and on a Theater that Station
//! manages, judged by the profile in force and audited first as `charge:m`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use guatiao::library::Object;
use guatiao::library::ProviderError;

use super::host_tests::{Host, Ran, data, exec};
use super::tests::station;
use super::*;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::config::{ConfigProvider, FileProvider};
use crate::directorates::q::terminal::{Spec, TerminalRun};
use crate::directorates::q::transport::{
    Capabilities, DirListing, FileData, Output, ReadSpec, RunSpec, Transport, TransportClient,
    WriteSpec,
};
use crate::directorates::registry::repair_requests::RepairRequestStore as _;
use crate::station::node::audit::ACT_ACTION;
use crate::station::node::host::HostRun;
use crate::station::node::host::tests::chosen_for;
use crate::station::server::charges::keep::AreaDesk;
use crate::station::server::reload::LiveConfig;

use host::{HostAct, TerminalAsk};

/// What the audit log held (the acts of `charge:m`) when a transport was asked to act.
type Seen = Arc<Mutex<Vec<usize>>>;

/// A host's transport that notes, before it does anything, how many acts of M the audit log holds.
struct Spy {
    inner: Host,
    audited: Arc<dyn Fn() -> usize + Send + Sync>,
    seen: Seen,
}

impl Spy {
    fn note(&self) {
        self.seen.lock().unwrap().push((self.audited)());
    }
}

impl Transport for Spy {
    fn capabilities(&self) -> Result<Capabilities, ProviderError> {
        self.inner.capabilities()
    }

    fn run(&self, spec: &RunSpec) -> Result<Output, ProviderError> {
        self.note();
        self.inner.run(spec)
    }

    fn read_file(&self, spec: &ReadSpec) -> Result<FileData, ProviderError> {
        self.note();
        self.inner.read_file(spec)
    }

    fn write_file(&self, spec: &WriteSpec) -> Result<(), ProviderError> {
        self.note();
        self.inner.write_file(spec)
    }

    fn list_dir(&self, path: &str) -> Result<DirListing, ProviderError> {
        self.note();
        self.inner.list_dir(path)
    }

    fn open_terminal(&self, spec: &Spec) -> Result<Object<dyn TerminalRun>, ProviderError> {
        self.note();
        self.inner.open_terminal(spec)
    }
}

/// The files of one host.
type Files = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// The other Station's node: `worker`'s host, and the Theaters of the records it was asked for.
struct Fleet {
    ran: Ran,
    stores: Mutex<BTreeMap<String, Files>>,
    audited: Arc<dyn Fn() -> usize + Send + Sync>,
    seen: Seen,
}

impl HostRun for Fleet {
    fn run(&self, _station: &str, _spec: &RunSpec) -> Result<Output, String> {
        Err("the tests reach hosts through client".to_owned())
    }

    fn client(
        &self,
        station: &str,
        theater: Option<&crate::directorates::m::theaters::Theater>,
    ) -> Result<TransportClient, String> {
        if station != "worker" {
            return Err(format!("no node record for Station {station:?}"));
        }
        let name = theater.map_or_else(
            || station.to_owned(),
            |theater| format!("{station}/{}", theater.id),
        );
        let files = Arc::clone(self.stores.lock().unwrap().entry(name.clone()).or_default());
        Ok(TransportClient::new(Box::new(Spy {
            inner: Host {
                name,
                ran: Arc::clone(&self.ran),
                files,
            },
            audited: Arc::clone(&self.audited),
            seen: Arc::clone(&self.seen),
        })))
    }
}

struct Kit {
    state: DaemonState,
    ran: Ran,
    seen: Seen,
}

/// Headquarters `test`, M's charge live on it, the Station `worker` known to its Registry and
/// managing a Theater `lab` (a record of its own configuration).
async fn kit(root: &Path) -> Kit {
    let mut state = station(root);
    std::fs::write(
        root.join("charges.toml"),
        "[charge.\"station:test\"]\nagent = \"M\"\nwake_every = \"none\"\n\
         [charge.m]\nagent = \"M\"\nwake_every = \"none\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("stations/worker")).unwrap();
    std::fs::write(
        root.join("stations/worker/theaters.toml"),
        "[theater.lab]\naccess = { ssh = { host = \"lab.example\" } }\n",
    )
    .unwrap();
    state.roster = Arc::new(crate::directorates::m::roster::Roster::read_dir(root).unwrap());
    let source: Arc<dyn ConfigProvider> = Arc::new(FileProvider::new(root));
    let snapshot = source.load("test").unwrap();
    state.config = Arc::new(LiveConfig::new(
        source,
        "test",
        snapshot,
        state.roster.clone(),
        None,
    ));
    state.intake.check_in("worker", Default::default()).unwrap();
    let ran = Ran::default();
    let seen = Seen::default();
    let intake = Arc::clone(&state.intake);
    let audited: Arc<dyn Fn() -> usize + Send + Sync> = Arc::new(move || {
        intake
            .list_audit_by_action(ACT_ACTION, 100)
            .unwrap()
            .iter()
            .filter(|record| record.actor == "charge:m")
            .count()
    });
    state.plugins.set_host_run(Arc::new(Fleet {
        ran: Arc::clone(&ran),
        stores: Mutex::default(),
        audited,
        seen: Arc::clone(&seen),
    }));
    crate::station::server::charges::tend(&state, true, true).await;
    assert!(state.charges.is_live("m"), "M's charge runs here");
    Kit { state, ran, seen }
}

fn desk(state: &DaemonState) -> AreaDesk {
    AreaDesk::new(state.clone(), ChargeScope::M, "M")
}

fn acts(state: &DaemonState) -> Vec<crate::directorates::registry::store::AuditRecord> {
    let mut found = state.intake.list_audit_by_action(ACT_ACTION, 100).unwrap();
    found.retain(|record| record.actor == "charge:m");
    found
}

fn write(path: &str, text: &str) -> HostAct {
    HostAct::Write {
        path: path.to_owned(),
        text: text.to_owned(),
        append: false,
        create_dirs: true,
    }
}

fn read(path: &str) -> HostAct {
    HostAct::Read {
        path: path.to_owned(),
        offset: None,
        limit: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_reads_writes_and_runs_on_another_stations_host_and_on_a_theater_it_manages() {
    let root = tempfile::tempdir().unwrap();
    let kit = kit(root.path()).await;
    let desk = desk(&kit.state);
    for (theater, name) in [(None, "worker"), (Some("lab"), "worker/lab")] {
        let at = ("worker", theater);
        let done = data(
            &desk
                .host_act(at, &exec(&["uname", "-a"]), "", None)
                .unwrap(),
        );
        assert_eq!(done["outcome"], "ran", "{name}: {done}");
        assert_eq!(done["stdout"], format!("ran on {name}"));
        let wrote = data(
            &desk
                .host_act(at, &write("/srv/note.txt", "kept"), "", None)
                .unwrap(),
        );
        assert_eq!(wrote["outcome"], "wrote", "{name}: {wrote}");
        let got = data(&desk.host_act(at, &read("/srv/note.txt"), "", None).unwrap());
        assert_eq!(
            (got["outcome"].as_str(), got["text"].as_str()),
            (Some("read"), Some("kept"))
        );
        let list = HostAct::List {
            path: "/srv".to_owned(),
        };
        let listed = data(&desk.host_act(at, &list, "", None).unwrap());
        assert_eq!(listed["entries"][0]["name"], "/srv/note.txt");
    }
    // The two hosts keep their own files: what M wrote on the Theater is not on the host.
    let other = data(
        &desk
            .host_act(("worker", None), &write("/srv/only-host", "x"), "", None)
            .unwrap(),
    );
    assert_eq!(other["outcome"], "wrote");
    let missing = desk.host_act(("worker", Some("lab")), &read("/srv/only-host"), "", None);
    assert!(missing.is_err_and(|error| error.contains("no such file")));
    assert_eq!(
        kit.ran.lock().unwrap()[..2],
        [
            "worker: uname -a".to_owned(),
            "worker/lab: uname -a".to_owned()
        ]
    );

    // Every act has its audit record before it runs: when the k-th transport call happened, the
    // log already held k records of `charge:m`.
    let seen = kit.seen.lock().unwrap().clone();
    assert_eq!(seen, (1..=seen.len()).collect::<Vec<_>>(), "{seen:?}");
    let found = acts(&kit.state);
    assert_eq!(found.len(), 10, "{found:?}");
    assert!(
        found
            .iter()
            .all(|record| record.resource.as_deref() == Some("station:worker"))
    );
    let on_lab = found
        .iter()
        .filter(|record| record.target.contains(" theater=lab"))
        .count();
    assert_eq!(on_lab, 5, "{found:?}");
    let wrote = found
        .iter()
        .find(|record| record.target.contains("verb=write") && record.target.contains("note.txt"))
        .unwrap();
    assert!(
        wrote.target.contains("bytes=4") && !wrote.target.contains("kept"),
        "{wrote:?}"
    );
    assert!(kit.state.intake.repair_requests().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_station_or_theater_is_refused_and_nothing_runs() {
    let root = tempfile::tempdir().unwrap();
    let kit = kit(root.path()).await;
    let desk = desk(&kit.state);
    let cases: [((&str, Option<&str>), &str); 4] = [
        (("nowhere", None), "unknown Station"),
        (("nowhere", Some("lab")), "unknown Station"),
        (("worker", Some("ghost")), "unknown Theater"),
        // A Theater of the Station `test`'s own records is not one `worker` manages.
        (("worker", Some("box")), "unknown Theater"),
    ];
    for (at, said) in cases {
        let error = desk.host_act(at, &exec(&["id"]), "", None).unwrap_err();
        assert!(error.contains(said), "{at:?}: {error}");
    }
    assert!(kit.ran.lock().unwrap().is_empty());
    assert!(kit.seen.lock().unwrap().is_empty());
    assert!(acts(&kit.state).is_empty(), "nothing was audited or acted");
    assert!(kit.state.intake.repair_requests().unwrap().is_empty());
    // Only M's charge reaches another Station's host.
    let station_desk = AreaDesk::new(
        kit.state.clone(),
        ChargeScope::Station("test".to_owned()),
        "M",
    );
    assert!(
        station_desk
            .host_act(("worker", None), &exec(&["id"]), "", None)
            .is_err_and(|error| error.contains("only M's charge"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_that_holds_write_files_a_request_and_writes_once_a_person_approves() {
    let root = tempfile::tempdir().unwrap();
    let kit = kit(root.path()).await;
    kit.state.config.set_effective_policy(chosen_for(
        "repair",
        &["read", "list", "exec"],
        &["exec", "read", "list", "write", "terminal"],
    ));
    let desk = desk(&kit.state);
    let held = data(
        &desk
            .host_act(
                ("worker", Some("lab")),
                &write("/etc/app.conf", "mode=safe"),
                "the setting drifted",
                None,
            )
            .unwrap(),
    );
    assert_eq!(held["outcome"], "waiting", "{held}");
    assert!(
        held["rule"].as_str().unwrap().contains("repair.unattended"),
        "{held}"
    );
    assert!(kit.seen.lock().unwrap().is_empty(), "held, not written");
    assert!(acts(&kit.state).is_empty(), "a held act is not an act yet");
    let filed = kit.state.intake.repair_requests().unwrap();
    assert_eq!(filed.len(), 1);
    assert_eq!(
        (
            filed[0].verb.as_str(),
            filed[0].station.as_str(),
            filed[0].asked_by.as_str(),
            filed[0].args[0].as_str()
        ),
        ("write", "worker", "charge:m", "target=lab")
    );
    // The profile takes a read unattended.
    let got = desk.host_act(("worker", Some("lab")), &read("/etc/app.conf"), "", None);
    assert!(got.is_err_and(|error| error.contains("no such file")));

    let id = filed[0].id.clone();
    kit.state
        .intake
        .decide_repair_request(
            &id,
            "person:ana",
            true,
            None,
            crate::station::node::local::unix_now(),
        )
        .unwrap();
    let wrote = data(
        &desk
            .host_act(
                ("worker", Some("lab")),
                &write("/etc/app.conf", "mode=safe"),
                "",
                Some(&id),
            )
            .unwrap(),
    );
    assert_eq!(wrote["outcome"], "wrote", "{wrote}");
    let again = data(
        &desk
            .host_act(
                ("worker", Some("lab")),
                &write("/etc/app.conf", "mode=safe"),
                "",
                Some(&id),
            )
            .unwrap(),
    );
    assert_eq!(again["outcome"], "refused", "an approval is used once");
    assert_eq!(
        acts(&kit.state)
            .iter()
            .filter(|record| record.target.contains("verb=write"))
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_drives_a_terminal_on_another_stations_theater() {
    let root = tempfile::tempdir().unwrap();
    let kit = kit(root.path()).await;
    let desk = desk(&kit.state);
    let at = ("worker", Some("lab"));
    let terminal = |ask| HostAct::Terminal { ask, wait_ms: None };
    let opened = data(
        &desk
            .host_act(
                at,
                &terminal(TerminalAsk::Open {
                    argv: vec!["sh".to_owned()],
                    cwd: None,
                }),
                "",
                None,
            )
            .unwrap(),
    );
    assert_eq!(opened["action"], "open", "{opened}");
    let sent = data(
        &desk
            .host_act(
                at,
                &terminal(TerminalAsk::Send {
                    input: "ls\n".to_owned(),
                }),
                "",
                None,
            )
            .unwrap(),
    );
    assert!(
        sent["output"].as_str().unwrap().contains("got: ls"),
        "{sent}"
    );
    let closed = data(
        &desk
            .host_act(at, &terminal(TerminalAsk::Close), "", None)
            .unwrap(),
    );
    assert_eq!(closed["running"], false);
    assert!(
        acts(&kit.state)
            .iter()
            .all(|record| record.target.contains(" theater=lab")),
        "{:?}",
        acts(&kit.state)
    );
    assert_eq!(acts(&kit.state).len(), 3);
}
