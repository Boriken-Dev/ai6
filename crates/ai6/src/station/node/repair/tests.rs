#![cfg(unix)]

use std::collections::BTreeSet;
use std::sync::Mutex;

use super::*;
use crate::bounds::Seconds;
use crate::wire::station_host::LogUnit;

/// One restart a fake host was asked for, with what the links named at that moment.
#[derive(Debug, Clone)]
struct Restarted {
    unit: String,
    current: Option<String>,
    node: Option<String>,
}

#[derive(Default)]
struct State {
    now: f64,
    restarts: Vec<Restarted>,
    after_answer: Vec<String>,
    bad: BTreeSet<String>,
    /// Releases whose unit stays up and never checks in.
    stale: BTreeSet<String>,
    /// Releases a restart does not replace the process of.
    stuck: BTreeSet<String>,
    seen: Option<f64>,
    checking: bool,
    run: u64,
}

/// A host whose service manager, check-ins and clock are one fake: a Station running a release
/// named in `bad` never comes up, and time passes only when something waits.
struct Host {
    layout: Layout,
    state: Mutex<State>,
}

impl Host {
    fn new(root: &Path) -> Arc<Self> {
        Arc::new(Self {
            layout: Layout {
                root: root.to_owned(),
            },
            state: Mutex::new(State {
                now: 1000.0,
                ..State::default()
            }),
        })
    }

    fn breaks(&self, release: &str) {
        self.state.lock().unwrap().bad.insert(release.to_owned());
    }

    fn goes_quiet(&self, release: &str) {
        self.state.lock().unwrap().stale.insert(release.to_owned());
    }

    fn does_not_restart(&self, release: &str) {
        self.state.lock().unwrap().stuck.insert(release.to_owned());
    }

    fn restarts(&self) -> Vec<Restarted> {
        self.state.lock().unwrap().restarts.clone()
    }

    fn running_is_bad(&self) -> bool {
        let state = self.state.lock().unwrap();
        self.layout
            .named_by(CURRENT)
            .is_some_and(|release| state.bad.contains(&release))
    }
}

impl ServiceControl for Host {
    fn restart(&self, unit: &str) -> Result<(), String> {
        let broken = self.running_is_bad();
        let mut state = self.state.lock().unwrap();
        state.restarts.push(Restarted {
            unit: unit.to_owned(),
            current: self.layout.named_by(CURRENT),
            node: self.layout.named_by(NODE),
        });
        let release = self.layout.named_by(CURRENT).unwrap_or_default();
        if state.stuck.contains(&release) {
            return Ok(());
        }
        state.run += 1;
        state.checking = !broken && !state.stale.contains(&release);
        state.seen = Some(if state.checking {
            state.now + 1.0
        } else {
            // What the process before the restart last said.
            state.now - 10.0
        });
        Ok(())
    }

    fn run_id(&self, _unit: &str) -> Result<Option<String>, String> {
        Ok(Some(self.state.lock().unwrap().run.to_string()))
    }

    fn restart_after_answer(&self, unit: &str) -> Result<(), String> {
        self.state
            .lock()
            .unwrap()
            .after_answer
            .push(unit.to_owned());
        Ok(())
    }

    fn active(&self, _unit: &str) -> Result<bool, String> {
        Ok(!self.running_is_bad())
    }

    fn logs(&self, unit: &str, read: &LogRead) -> Result<LogText, String> {
        Ok(LogText::new(format!("{unit}: {}", read.args().join(" "))))
    }

    fn config_check(&self, binary: &Path) -> Result<CheckRun, String> {
        Ok(CheckRun {
            code: Some(0),
            output: format!("{} says fine", binary.display()),
        })
    }
}

impl CheckIns for Host {
    fn last_seen(&self, _within: Duration) -> Result<Option<f64>, String> {
        Ok(self.state.lock().unwrap().seen)
    }
}

impl Clock for Host {
    fn now(&self) -> f64 {
        self.state.lock().unwrap().now
    }

    fn pause(&self, span: Duration) {
        let mut state = self.state.lock().unwrap();
        state.now += span.as_secs_f64();
        if state.checking {
            state.seen = Some(state.now + 1.0);
        }
    }
}

struct Install {
    dir: tempfile::TempDir,
    host: Arc<Host>,
    repair: Repair,
}

/// Installed releases are read-only, which a temporary directory cannot remove on its own: they
/// would stay behind in the test's temporary directory.
impl Drop for Install {
    fn drop(&mut self) {
        let _ = super::remove_release(&self.dir.path().join("station").join(RELEASES));
    }
}

fn install_with(keep: u32) -> Install {
    install_waiting(keep, 1)
}

fn install_waiting(keep: u32, stable: u32) -> Install {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(&dir.path().join("station"));
    let limits = NodeLimits {
        install_dir: Some(dir.path().join("station").display().to_string()),
        releases_keep: keep,
        health_wait: Seconds::new(5),
        health_stable: stable,
        ..NodeLimits::default()
    };
    fs::create_dir_all(dir.path().join("station").join(RELEASES)).unwrap();
    let repair = Repair::new(
        limits,
        host.clone(),
        host.clone(),
        host.clone(),
        Duration::from_secs(1),
    );
    Install { dir, host, repair }
}

impl Install {
    fn root(&self) -> PathBuf {
        self.dir.path().join("station")
    }

    /// Puts release `id`'s files where a delivery leaves them and writes their manifest, which it
    /// returns the path of.
    fn stage(&self, id: &str, files: &[(&str, &str, bool)]) -> PathBuf {
        let partial = self.root().join(INCOMING).join(id);
        for (path, text, _) in files {
            let file = partial.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        let manifest = Manifest::new(
            id,
            files
                .iter()
                .map(|(path, text, executable)| {
                    ManifestFile::new(*path, sha256_hex(text.as_bytes()), *executable)
                })
                .collect(),
        );
        let file = self.dir.path().join(format!("{id}.manifest.json"));
        fs::write(&file, serde_json::to_vec(&manifest).unwrap()).unwrap();
        file
    }

    /// `files` as the slice `stage` takes.
    fn slice<'a>(files: &'a [(&'static str, String, bool)]) -> Vec<(&'static str, &'a str, bool)> {
        files
            .iter()
            .map(|(path, text, executable)| (*path, text.as_str(), *executable))
            .collect()
    }

    fn files(id: &str) -> Vec<(&'static str, String, bool)> {
        vec![
            ("bin/ai6", format!("the program of {id}"), true),
            ("lib/station/plugin.so", format!("a library of {id}"), false),
        ]
    }

    fn put(&self, id: &str) -> Result<Report, RepairError> {
        let owned = Self::files(id);
        let files: Vec<(&str, &str, bool)> = owned
            .iter()
            .map(|(path, text, executable)| (*path, text.as_str(), *executable))
            .collect();
        let manifest = self.stage(id, &files);
        self.repair.install(id, &manifest, None)
    }

    fn layout(&self) -> Layout {
        Layout { root: self.root() }
    }

    fn moved(report: Report) -> MoveReport {
        match report {
            Report::Install(moved) | Report::Rollback(moved) => moved,
            other => panic!("not a move: {other:?}"),
        }
    }
}

#[test]
fn install_checks_every_hash_before_switching() {
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    let restarts = install.host.restarts().len();

    // One file of the release is not what the manifest says.
    let manifest = install.stage(
        "r2",
        &[
            ("bin/ai6", "the program of r2", true),
            ("lib/a.so", "a", false),
        ],
    );
    fs::write(
        install.root().join(INCOMING).join("r2").join("lib/a.so"),
        "not a",
    )
    .unwrap();
    let Err(RepairError::Refused { message }) = install.repair.install("r2", &manifest, None)
    else {
        panic!("a release with a file that is not in its manifest was installed");
    };
    assert!(message.contains("lib/a.so"), "{message}");
    let layout = install.layout();
    assert_eq!(layout.named_by(CURRENT).as_deref(), Some("r1"));
    assert!(
        !layout.release("r2").exists(),
        "a release was installed unchecked"
    );
    assert_eq!(
        install.host.restarts().len(),
        restarts,
        "the Station was restarted"
    );

    // A file the manifest does not list, one it lists and the release lacks, and a path out of the
    // release are each refused too. A refused delivery is gone: it is delivered again.
    let manifest = install.stage(
        "r2",
        &[
            ("bin/ai6", "the program of r2", true),
            ("lib/a.so", "a", false),
        ],
    );
    fs::write(
        install
            .root()
            .join(INCOMING)
            .join("r2")
            .join("lib/extra.so"),
        "x",
    )
    .unwrap();
    let Err(RepairError::Refused { message }) = install.repair.install("r2", &manifest, None)
    else {
        panic!("an unlisted file was installed");
    };
    assert!(message.contains("lib/extra.so"), "{message}");

    // (Delivered again, since the refused one is gone.)
    let manifest = install.stage(
        "r2",
        &[
            ("bin/ai6", "the program of r2", true),
            ("lib/a.so", "a", false),
        ],
    );
    let escaping = Manifest::new(
        "r2",
        vec![ManifestFile::new("bin/../../etc/x", "0".repeat(64), false)],
    );
    let file = install.dir.path().join("escaping.json");
    fs::write(&file, serde_json::to_vec(&escaping).unwrap()).unwrap();
    let Err(RepairError::Refused { message }) = install.repair.install("r2", &file, None) else {
        panic!("a path out of the release was accepted");
    };
    assert!(message.contains("not a file of a release"), "{message}");

    // The digest a decision approved must be the manifest's.
    let Err(RepairError::Refused { message }) =
        install
            .repair
            .install("r2", &manifest, Some(&"0".repeat(64)))
    else {
        panic!("a manifest other than the approved one was used");
    };
    assert!(message.contains("not the one approved"), "{message}");
}

#[test]
fn an_install_leaves_nothing_behind_once_its_test_ends() {
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    let dir = install.dir.path().to_path_buf();
    drop(install);
    assert!(!dir.exists(), "{} is left behind", dir.display());
}

#[test]
fn an_installed_file_has_the_access_its_manifest_gives_it() {
    use std::os::unix::fs::PermissionsExt as _;
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    let mode = |path: &str| {
        fs::metadata(install.layout().release("r1").join(path))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    // Installed files are read-only: a program that runs is not one a peer can then rewrite.
    assert_eq!(mode("bin/ai6"), 0o555);
    assert_eq!(mode("lib/station/plugin.so"), 0o444);
    let dir = fs::metadata(install.layout().release("r1").join("bin")).unwrap();
    assert_eq!(dir.permissions().mode() & 0o777, 0o555);
}

#[test]
fn a_release_that_fails_the_health_wait_is_rolled_back() {
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    install.host.breaks("r2");

    let report = Install::moved(install.put("r2").unwrap());
    assert!(!report.ok);
    assert!(report.rolled_back, "{report:?}");
    assert_eq!(report.current.as_deref(), Some("r1"));
    assert_eq!(report.previous.as_deref(), Some("r1"));
    assert!(
        report
            .reason
            .as_deref()
            .unwrap_or_default()
            .contains("was not up and checking in"),
        "{report:?}"
    );
    let layout = install.layout();
    assert_eq!(layout.named_by(CURRENT).as_deref(), Some("r1"));
    assert_eq!(layout.named_by(NODE).as_deref(), Some("r1"));
    // The Station was restarted onto r2, then back onto r1.
    let restarts = install.host.restarts();
    let last = &restarts[restarts.len() - 2..];
    assert_eq!(last[0].current.as_deref(), Some("r2"));
    assert_eq!(last[1].current.as_deref(), Some("r1"));
    assert!(!Report::Install(report).ok());
}

#[test]
fn the_node_moves_forward_only_after_the_health_wait() {
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    install.host.breaks("r2");
    assert!(!Install::moved(install.put("r2").unwrap()).ok);
    assert_eq!(install.layout().named_by(NODE).as_deref(), Some("r1"));

    let report = Install::moved(install.put("r3").unwrap());
    assert!(
        report.ok && report.node_moved && report.restart_node,
        "{report:?}"
    );
    assert_eq!(install.layout().named_by(NODE).as_deref(), Some("r3"));
    // When the Station was restarted onto r3 the node still ran r1.
    let restart = install
        .host
        .restarts()
        .into_iter()
        .find(|restart| restart.current.as_deref() == Some("r3"))
        .unwrap();
    assert_eq!(restart.node.as_deref(), Some("r1"));
    assert_eq!(restart.unit, "ai6-station.service");
    assert!(Report::Install(report).restart_node());
}

#[test]
fn rollback_names_the_release_it_returned_to() {
    let install = install_with(3);
    for id in ["r1", "r2", "r3"] {
        assert!(Install::moved(install.put(id).unwrap()).ok);
    }
    let back = Install::moved(install.repair.rollback(None).unwrap());
    assert!(back.ok, "{back:?}");
    assert_eq!(back.release, "r2");
    assert_eq!(back.previous.as_deref(), Some("r3"));
    assert_eq!(install.layout().named_by(CURRENT).as_deref(), Some("r2"));
    assert_eq!(install.layout().named_by(NODE).as_deref(), Some("r2"));

    // A release named is the one returned to; the current one is not.
    let named = Install::moved(install.repair.rollback(Some("r1")).unwrap());
    assert_eq!(named.release, "r1");
    let Err(RepairError::Refused { message }) = install.repair.rollback(Some("r1")) else {
        panic!("a rollback to the current release was taken");
    };
    assert!(message.contains("current"), "{message}");
    assert!(install.repair.rollback(Some("nope")).is_err());

    // One that does not get healthy leaves the Station on the release it was on.
    install.host.breaks("r3");
    let refused = Install::moved(install.repair.rollback(Some("r3")).unwrap());
    assert!(!refused.ok && refused.rolled_back);
    assert_eq!(refused.release, "r3");
    assert_eq!(refused.current.as_deref(), Some("r1"));
}

#[test]
fn a_torn_history_is_named_and_a_whole_one_is_written_with_nothing_beside_it() {
    let install = install_with(0);
    let layout = install.layout();
    let file = layout.history();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let beside = || fs::read_dir(file.parent().unwrap()).unwrap().count();
    let before = beside();
    History::default().push(&layout, "r1").unwrap();
    assert_eq!(beside(), before + 1);
    let text = fs::read(&file).unwrap();
    fs::write(&file, &text[..text.len() / 2]).unwrap();
    let said = History::read(&layout).unwrap_err().to_string();
    assert!(said.contains(&file.display().to_string()), "{said}");
}

#[test]
fn pruning_keeps_current_and_node() {
    let install = install_with(0);
    let layout = install.layout();
    let mut history = History::default();
    for id in ["r1", "r2", "r3", "r4"] {
        fs::create_dir_all(layout.release(id).join("bin")).unwrap();
        history.push(&layout, id).unwrap();
    }
    point(&layout.link(CURRENT), &layout.release("r3")).unwrap();
    point(&layout.link(NODE), &layout.release("r1")).unwrap();

    let removed = install.repair.prune(&layout, &history).unwrap();
    assert_eq!(removed, ["r2", "r4"], "the oldest others go; none is held");
    assert!(layout.release("r1").is_dir() && layout.release("r3").is_dir());
    assert!(!layout.release("r2").exists() && !layout.release("r4").exists());
    assert_eq!(layout.named_by(CURRENT).as_deref(), Some("r3"));
    assert_eq!(layout.named_by(NODE).as_deref(), Some("r1"));

    // Keeping two leaves what is held and the two newest of the rest.
    let install = install_with(2);
    let layout = install.layout();
    let mut history = History::default();
    for id in ["a", "b", "c", "d", "e"] {
        fs::create_dir_all(layout.release(id)).unwrap();
        history.push(&layout, id).unwrap();
    }
    point(&layout.link(CURRENT), &layout.release("e")).unwrap();
    point(&layout.link(NODE), &layout.release("e")).unwrap();
    let removed = install.repair.prune(&layout, &history).unwrap();
    assert_eq!(removed, ["a", "b"]);
}

#[test]
fn install_without_install_dir_is_unsupported_naming_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(dir.path());
    let repair = Repair::new(
        NodeLimits::default(),
        host.clone(),
        host.clone(),
        host.clone(),
        Duration::from_secs(1),
    );
    let manifest = dir.path().join("m.json");
    fs::write(&manifest, "{}").unwrap();
    for refused in [
        repair.install("r1", &manifest, None),
        repair.rollback(None),
        repair.config_check(),
    ] {
        let Err(RepairError::Unsupported { setting, .. }) = refused else {
            panic!("a verb that needs the install directory ran without one");
        };
        assert_eq!(setting, "[node] install_dir");
    }
    // What needs no install directory still works.
    let Report::Status(status) = repair.status().unwrap() else {
        panic!("not a status");
    };
    assert_eq!(status.station_unit, "ai6-station.service");
    assert_eq!(status.station_active, Some(true));
    assert!(status.current.is_none() && status.releases.is_empty());
    assert!(matches!(repair.restart().unwrap(), Report::Restart(_)));
    let asked = LogRead::last(7).since(Some(60));
    assert!(matches!(repair.logs(&asked).unwrap(), Report::Logs(logs)
        if logs.text == "ai6-station.service: --lines 7 --since 60"));
    let node = LogRead::default().unit(Some(LogUnit::Node));
    assert!(matches!(repair.logs(&node).unwrap(), Report::Logs(logs)
        if logs.unit == "ai6-theater.service" && logs.lines == 100));
}

#[test]
fn status_and_config_check_name_the_current_release() {
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    assert!(Install::moved(install.put("r2").unwrap()).ok);
    let Report::Status(status) = install.repair.status().unwrap() else {
        panic!("not a status");
    };
    assert_eq!(status.current.as_deref(), Some("r2"));
    assert_eq!(status.node.as_deref(), Some("r2"));
    assert_eq!(status.releases, ["r1", "r2"]);
    assert!(
        status.last_check_in.is_some() && status.problems.is_empty(),
        "{status:?}"
    );
    let Report::ConfigCheck(run) = install.repair.config_check().unwrap() else {
        panic!("not a check");
    };
    assert!(
        run.output.contains("current/bin/ai6"),
        "the current release's program is the one that checks: {}",
        run.output
    );
}

#[test]
fn a_report_is_one_json_object_that_names_its_verb() {
    let install = install_with(3);
    let report = install.put("r1").unwrap();
    let text = serde_json::to_string(&report).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["verb"], "install");
    assert_eq!(value["release"], "r1");
    assert_eq!(serde_json::from_str::<Report>(&text).unwrap(), report);
    let error = serde_json::to_value(RepairError::Unsupported {
        setting: "[node] install_dir".to_owned(),
        message: "x".to_owned(),
    })
    .unwrap();
    assert_eq!(error["kind"], "unsupported");
}

/// A user unit of the systemd that runs the test, restarted through the real manager; only with
/// `AI6_TEST_SYSTEMD_USER=1`.
#[test]
fn repair_live() {
    if std::env::var("AI6_TEST_SYSTEMD_USER").as_deref() != Ok("1") {
        eprintln!(
            "skipped repair_live: AI6_TEST_SYSTEMD_USER=1 runs it against `systemctl --user`"
        );
        return;
    }
    let unit = format!("ai6-repair-live-{}", std::process::id());
    let started = std::process::Command::new("systemd-run")
        .args([
            "--user",
            "--collect",
            &format!("--unit={unit}"),
            "--",
            "sleep",
            "600",
        ])
        .status()
        .unwrap();
    assert!(started.success(), "a user unit could not be started");
    let service = SystemService::new(Duration::from_secs(1)).for_user();
    let unit_name = format!("{unit}.service");
    let outcome = std::panic::catch_unwind(|| {
        assert!(service.active(&unit_name).unwrap());
        service.restart(&unit_name).unwrap();
        assert!(
            service.active(&unit_name).unwrap(),
            "not running after restart"
        );
        assert!(service.logs(&unit_name, &LogRead::last(5)).is_ok());
        let named = LogRead::last(5).contains(Some("no such words".to_owned()));
        assert_eq!(service.logs(&unit_name, &named).unwrap().text, "");
        service.restart_after_answer(&unit_name).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        assert!(
            service.active(&unit_name).unwrap(),
            "not running after a late restart"
        );
    });
    let _ = std::process::Command::new("systemctl")
        .args(["--user", "stop", &unit_name])
        .status();
    outcome.unwrap();
}

/// The same, for an account that asks with a file: the test is the unit that takes the request, and
/// the node's restart is the end of its own process. Only with `AI6_TEST_SYSTEMD_USER=1`.
#[test]
fn repair_live_by_request() {
    if std::env::var("AI6_TEST_SYSTEMD_USER").as_deref() != Ok("1") {
        eprintln!(
            "skipped repair_live_by_request: AI6_TEST_SYSTEMD_USER=1 runs it against `systemctl --user`"
        );
        return;
    }
    let unit = format!("ai6-repair-request-{}", std::process::id());
    let started = std::process::Command::new("systemd-run")
        .args([
            "--user",
            "--collect",
            "--property=Restart=always",
            "--property=RestartSec=0",
            &format!("--unit={unit}"),
            "--",
            "sleep",
            "600",
        ])
        .status()
        .unwrap();
    assert!(started.success(), "a user unit could not be started");
    let unit_name = format!("{unit}.service");
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("restart-station");
    let limits = NodeLimits {
        restart_request: Some(file.to_str().unwrap().to_owned()),
        restart_request_wait: Seconds::new(20),
        ..NodeLimits::default()
    };
    let service = SystemService::new(Duration::from_secs(1))
        .for_user()
        .by(&limits);
    let outcome = std::panic::catch_unwind(|| {
        let first = service.run_id(&unit_name).unwrap();
        assert!(first.is_some());
        let host = {
            let unit_name = unit_name.clone();
            let request = take(file.clone());
            std::thread::spawn(move || {
                request.join().unwrap();
                std::process::Command::new("systemctl")
                    .args(["--user", "restart", &unit_name])
                    .status()
                    .unwrap()
            })
        };
        service.restart(&unit_name).unwrap();
        assert!(host.join().unwrap().success());
        let second = service.run_id(&unit_name).unwrap();
        assert!(second.is_some() && second != first, "{first:?} {second:?}");
        service.restart_after_answer(&unit_name).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        let third = service.run_id(&unit_name).unwrap();
        assert!(third.is_some() && third != second, "{second:?} {third:?}");
        assert!(!file.exists(), "the node's own restart left a request");
    });
    let _ = std::process::Command::new("systemctl")
        .args(["--user", "stop", &unit_name])
        .status();
    outcome.unwrap();
}

fn request_in(folder: &Path, wait: Duration) -> Request {
    Request {
        file: folder.join("restart-station"),
        wait,
    }
}

/// What the host's unit does, by hand: waits for the request, notes how long the file is, removes it.
fn take(file: PathBuf) -> std::thread::JoinHandle<u64> {
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        loop {
            if let Ok(made) = fs::symlink_metadata(&file) {
                fs::remove_file(&file).unwrap();
                return made.len();
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "no request was made"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    })
}

#[test]
fn a_restart_is_asked_for_with_an_empty_file_and_waited_for() {
    let folder = tempfile::tempdir().unwrap();
    let request = request_in(folder.path(), Duration::from_secs(20));
    let unit = take(request.file.clone());
    let looks = std::cell::Cell::new(0);
    request
        .ask(|| {
            assert!(
                !request.file.exists(),
                "the service was looked at before the request was taken"
            );
            looks.set(looks.get() + 1);
            looks.get() == 3
        })
        .unwrap();
    assert_eq!(unit.join().unwrap(), 0, "the request holds something");
    assert_eq!(looks.get(), 3, "the service was not waited for");
}

#[test]
fn a_request_nobody_takes_is_withdrawn_and_said() {
    let folder = tempfile::tempdir().unwrap();
    let request = request_in(folder.path(), Duration::from_millis(300));
    let error = request.ask(|| true).unwrap_err();
    assert!(
        error.contains("restart-station") && error.contains("nothing on this host took"),
        "{error}"
    );
    assert!(
        !request.file.exists(),
        "a request left behind restarts the Station later"
    );
}

#[test]
fn a_request_taken_without_a_restart_is_not_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let request = request_in(folder.path(), Duration::from_secs(2));
    let unit = take(request.file.clone());
    let error = request.ask(|| false).unwrap_err();
    unit.join().unwrap();
    assert!(error.contains("did not start again"), "{error}");
}

#[test]
fn a_request_file_is_an_absolute_path() {
    let with = |file: &str| NodeLimits {
        restart_request: Some(file.to_owned()),
        ..NodeLimits::default()
    };
    for file in ["", "restart-station", "../restart", "/run/a\nb"] {
        assert!(with(file).validate().is_err(), "{file:?} was taken");
    }
    assert!(with("/run/ai6-node/restart-station").validate().is_ok());
    let never = NodeLimits {
        restart_request_wait: Seconds::new(0),
        ..NodeLimits::default()
    };
    assert!(never.validate().is_err());
}

#[test]
fn a_delivered_directory_that_is_a_link_is_refused() {
    let install = install_with(3);
    let manifest = install.stage("r1", &Install::slice(&Install::files("r1")));
    // The delivered directory is replaced by a link to a tree somewhere else.
    let delivered = install.root().join(INCOMING).join("r1");
    let elsewhere = install.dir.path().join("elsewhere");
    fs::rename(&delivered, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &delivered).unwrap();
    let Err(RepairError::Refused { message }) = install.repair.install("r1", &manifest, None)
    else {
        panic!("a release that is a link was installed");
    };
    assert!(message.contains("link"), "{message}");
    assert!(!install.layout().release("r1").exists());
}

#[test]
fn a_link_inside_a_delivery_is_refused() {
    let install = install_with(3);
    let manifest = install.stage("r1", &Install::slice(&Install::files("r1")));
    let delivered = install.root().join(INCOMING).join("r1");
    fs::remove_file(delivered.join("bin/ai6")).unwrap();
    let secret = install.dir.path().join("elsewhere");
    fs::write(&secret, "the program of r1").unwrap();
    std::os::unix::fs::symlink(&secret, delivered.join("bin/ai6")).unwrap();
    let Err(RepairError::Refused { message }) = install.repair.install("r1", &manifest, None)
    else {
        panic!("a link inside a release was installed");
    };
    assert!(message.contains("link"), "{message}");
    assert!(!install.layout().release("r1").exists());
}

#[test]
fn what_runs_is_a_copy_of_what_was_hashed_not_the_delivered_file() {
    let install = install_with(3);
    let manifest = install.stage("r1", &Install::slice(&Install::files("r1")));
    let delivered = install.root().join(INCOMING).join("r1");
    // A peer keeps a handle to the delivered file and rewrites it after the install.
    let file = fs::OpenOptions::new()
        .write(true)
        .open(delivered.join("bin/ai6"))
        .unwrap();
    assert!(Install::moved(install.repair.install("r1", &manifest, None).unwrap()).ok);
    use std::io::Write as _;
    let mut file = file;
    let _ = file.write_all(b"something else");
    let installed = fs::read_to_string(install.layout().release("r1").join("bin/ai6")).unwrap();
    assert_eq!(
        installed, "the program of r1",
        "a late write reached the installed file"
    );
}

#[test]
fn a_release_nobody_installed_is_not_returned_to() {
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    assert!(Install::moved(install.put("r2").unwrap()).ok);
    // A directory a peer made by hand beside the releases, which no manifest ever covered.
    let layout = install.layout();
    fs::create_dir_all(layout.release("hand-made").join("bin")).unwrap();
    fs::write(layout.release("hand-made").join("bin/ai6"), "x").unwrap();
    let Err(RepairError::Refused { message }) = install.repair.rollback(Some("hand-made")) else {
        panic!("a rollback went to a release no install made");
    };
    assert!(message.contains("not installed by"), "{message}");
    assert_eq!(layout.named_by(CURRENT).as_deref(), Some("r2"));
}

#[test]
fn an_installed_release_that_was_changed_is_not_returned_to() {
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    assert!(Install::moved(install.put("r2").unwrap()).ok);
    let layout = install.layout();
    // Whoever can write the install directory swaps the code after it was checked.
    use std::os::unix::fs::PermissionsExt as _;
    let bin = layout.release("r1").join("bin");
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let program = bin.join("ai6");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&program, "swapped").unwrap();
    let Err(RepairError::Refused { .. }) = install.repair.rollback(Some("r1")) else {
        panic!("a rollback went to a release that is not what it was installed as");
    };
    assert_eq!(layout.named_by(CURRENT).as_deref(), Some("r2"));
}

#[test]
fn the_summary_names_every_file_with_its_digest() {
    let install = install_with(3);
    let manifest = install.stage("r1", &Install::slice(&Install::files("r1")));
    let Report::Manifest(read) = install.repair.summarise(&manifest).unwrap() else {
        panic!("not a manifest report");
    };
    assert_eq!(read.release, "r1");
    assert_eq!(read.files, 2);
    assert!(
        read.summary.contains("bin/ai6")
            && read.summary.contains(&sha256_hex(b"the program of r1"))
            && read.summary.contains(&read.sha256),
        "{}",
        read.summary
    );
}

#[test]
fn a_unit_that_is_up_but_checked_in_before_the_restart_is_not_healthy() {
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    install.host.goes_quiet("r2");
    let report = Install::moved(install.put("r2").unwrap());
    assert!(!report.ok && report.rolled_back, "{report:?}");
    assert!(
        report
            .reason
            .as_deref()
            .unwrap_or_default()
            .contains("checking in"),
        "{report:?}"
    );
}

#[test]
fn a_release_must_check_in_several_times_in_a_row() {
    let install = install_waiting(3, 3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    // The fake checks in once a poll: three in a row are three polls.
    assert!(Install::moved(install.put("r2").unwrap()).ok);
    install.host.goes_quiet("r3");
    let report = Install::moved(install.put("r3").unwrap());
    assert!(!report.ok && report.rolled_back, "{report:?}");
}

#[test]
fn a_restart_that_left_the_old_process_running_is_not_health() {
    let install = install_with(3);
    assert!(Install::moved(install.put("r1").unwrap()).ok);
    install.host.does_not_restart("r2");
    let report = Install::moved(install.put("r2").unwrap());
    assert!(
        !report.ok,
        "check-ins of the process that was running before the restart passed a release that never started: {report:?}"
    );
}

#[test]
fn a_unit_name_that_is_a_command_is_refused() {
    for name in ["x\" & calc & \"", "a;b", "a$(b)", "a`b`", "a\nb"] {
        let limits = NodeLimits {
            node_unit: Some(name.to_owned()),
            ..NodeLimits::default()
        };
        assert!(limits.validate().is_err(), "{name:?} was taken as a unit");
    }
    let ok = NodeLimits {
        node_unit: Some("AI6 Node".to_owned()),
        station_unit: Some("ai6-station.service".to_owned()),
        ..NodeLimits::default()
    };
    assert!(ok.validate().is_ok());
}

/// The digest a manifest and a downloaded file are compared by is lowercase hex, two digits a
/// byte, as it was when it was written by hand.
#[test]
fn a_digest_is_lowercase_hex_as_it_always_was() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}
