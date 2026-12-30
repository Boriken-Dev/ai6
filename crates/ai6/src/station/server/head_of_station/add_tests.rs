//! M adds a second Station to an account of its own on this machine, over ssh on loopback.

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::host_tests::data;
use super::tests::station;
use super::*;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::config::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};
use crate::station::node::audit::ACT_ACTION;
use crate::station::server::charges::keep::{AreaDesk, NewStation};
use crate::station::server::reload::LiveConfig;

const WAIT: Duration = Duration::from_secs(20);

/// A `systemctl` that keeps one service: `DIR` holds its unit, whether it is enabled, and its process.
const SYSTEMCTL: &str = r#"#!/bin/sh
dir='DIR'
[ "$1" = --user ] && shift
verb=$1
for unit; do :; done
running() { [ -s "$dir/pid" ] && kill -0 "$(cat "$dir/pid")" 2>/dev/null; }
case $verb in
daemon-reload) echo reload >> "$dir/calls" ;;
enable) echo enable >> "$dir/calls"; : > "$dir/enabled" ;;
is-enabled) [ -e "$dir/enabled" ] ;;
is-active) running ;;
show) if running; then cat "$dir/pid"; else echo 0; fi ;;
restart)
  echo restart >> "$dir/calls"
  running && kill "$(cat "$dir/pid")"
  line=$(sed -n 's/^ExecStart=//p' "$HOME/.config/systemd/user/$unit")
  nohup sh -c "exec $line" >> "$dir/log" 2>&1 < /dev/null &
  echo $! > "$dir/pid" ;;
*) exit 1 ;;
esac
"#;

const LOGINCTL: &str = r#"#!/bin/sh
case $1 in
show-user) [ -e 'DIR/linger' ] && echo Linger=yes || echo Linger=no ;;
enable-linger) : > 'DIR/linger' ;;
esac
"#;

/// An account of its own on this machine: an `sshd` on loopback whose logins have a throwaway home
/// and a service manager of their own.
struct Account {
    dir: tempfile::TempDir,
    port: u16,
    server: Child,
}

impl Drop for Account {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        if let Ok(pid) = std::fs::read_to_string(self.path("pid")) {
            let _ = Command::new("kill").arg(pid.trim()).status();
        }
    }
}

impl Account {
    /// `None` where the machine has no OpenSSH server, no machine ID, or the test runs as root, whose
    /// Station takes the system's own directories.
    fn open() -> Option<Self> {
        let sshd = ["/usr/sbin/sshd", "/usr/local/sbin/sshd"]
            .into_iter()
            .find(|path| Path::new(path).is_file())?;
        if rustix::process::geteuid().is_root()
            || std::fs::read_to_string("/etc/machine-id").map_or(true, |id| id.trim().is_empty())
        {
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).display().to_string();
        for key in ["host", "client"] {
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f", &at(key)])
                .status()
                .ok()?;
            assert!(made.success(), "ssh-keygen");
        }
        std::fs::create_dir_all(at("home")).unwrap();
        std::fs::create_dir_all(at("bin")).unwrap();
        let own = dir.path().display().to_string();
        for (name, text) in [("systemctl", SYSTEMCTL), ("loginctl", LOGINCTL)] {
            let path = at(&format!("bin/{name}"));
            std::fs::write(&path, text.replace("DIR", &own)).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|free| free.local_addr())
            .unwrap()
            .port();
        let config = format!(
            "ListenAddress 127.0.0.1:{port}\nHostKey {}\nAuthorizedKeysFile {}\nPidFile none\nUsePAM no\n\
             StrictModes no\nPasswordAuthentication no\nMaxSessions 100\nMaxStartups 100\n\
             Subsystem sftp internal-sftp\nSetEnv HOME={} PATH={}:/usr/local/bin:/usr/bin:/bin\n",
            at("host"),
            at("client.pub"),
            at("home"),
            at("bin"),
        );
        std::fs::write(at("config"), config).unwrap();
        let server = Command::new(sshd)
            .args(["-D", "-e", "-f", &at("config")])
            .stdin(Stdio::null())
            .stderr(std::fs::File::create(at("sshd.log")).unwrap())
            .spawn()
            .unwrap();
        let mut opened = Self { dir, port, server };
        let began = Instant::now();
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(
                opened.server.try_wait().unwrap().is_none() && began.elapsed() < WAIT,
                "sshd did not start: {}",
                opened.read("sshd.log")
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Some(opened)
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    /// Every file of the home but what the running Station itself writes.
    fn files(&self) -> Vec<(std::path::PathBuf, std::time::SystemTime)> {
        let mut found = Vec::new();
        let mut left = vec![
            self.path("home/.config"),
            self.path("home/.local/share/ai6"),
        ];
        while let Some(dir) = left.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let meta = entry.metadata().unwrap();
                if meta.is_dir() {
                    left.push(entry.path());
                } else {
                    found.push((entry.path(), meta.modified().unwrap()));
                }
            }
        }
        found.sort();
        found
    }
}

/// The program as a release: without its debug information where `strip` is there, for the copy's sake.
fn release(root: &Path) -> std::path::PathBuf {
    let built = crate::test_binaries::beside("ai6", "cargo build -p ai6 --features ai6/cli");
    let dir = root.join("release");
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let to = dir.join("bin/ai6");
    let stripped = Command::new("strip")
        .arg("-S")
        .arg("-o")
        .args([&to, &built])
        .status()
        .is_ok_and(|status| status.success());
    if !stripped {
        std::fs::copy(&built, &to).unwrap();
    }
    dir
}

/// Headquarters `test` with M's charge live, its configuration in a database and its Registry in a
/// directory, both of which another account's Station of this machine opens too.
async fn headquarters(root: &Path) -> (DaemonState, Arc<dyn ConfigProvider>) {
    let mut state = station(root);
    std::fs::write(
        root.join("charges.toml"),
        "[charge.\"station:test\"]\nagent = \"M\"\nwake_every = \"none\"\n\
         [charge.m]\nagent = \"M\"\nwake_every = \"none\"\n",
    )
    .unwrap();
    state.roster = Arc::new(crate::directorates::m::roster::Roster::read_dir(root).unwrap());
    let database = format!("sqlite:{}", root.join("ai6.db").display());
    let source: Arc<dyn ConfigProvider> = Arc::new(SqlProvider::open(&database).unwrap());
    source
        .put(
            ConfigRecord::Station,
            &ConfigScope::Global,
            ConfigRecord::SINGLETON_KEY,
            &crate::StoredRecord::from_serde(&serde_json::json!({
                "scheduler": {"check_in": 1},
                "node": {"health_wait": 60, "health_stable": 1, "station_unit": "other.service"},
            }))
            .unwrap(),
        )
        .unwrap();
    let snapshot = source.load("test").unwrap();
    state.config = Arc::new(LiveConfig::new(
        source.clone(),
        "test",
        snapshot,
        state.roster.clone(),
        None,
    ));
    let file = root.join("ai6.cfg");
    std::fs::write(
        &file,
        format!(
            "[provider]\nlocation = '{database}'\n[registry]\nlocation = '{}'\n\
             [station]\nid = 'test'\nstate_dir = '{}'\n",
            root.join("registry").display(),
            root.join("state").display(),
        ),
    )
    .unwrap();
    state.station.bootstrap = Some(crate::station::server::config::StartedFrom(Arc::new(
        crate::bootstrap::Bootstrap::find(Some(&file)).unwrap(),
    )));
    crate::station::server::charges::tend(&state, true, true).await;
    assert!(state.charges.is_live("m"), "M's charge runs here");
    // The transports a Station has, in the place of the mocks M's charge started with.
    state.plugins = Arc::new(crate::station::plugins::Plugins::scan(&[]));
    (state, source)
}

fn adding(account: &Account, release: &Path, dry_run: bool) -> NewStation {
    serde_json::from_value(serde_json::json!({
        "id": "east",
        "host": format!("127.0.0.1:{}", account.port),
        "identity": account.path("client"),
        "trust_on_first_use": true,
        "roles": ["execution"],
        "labels": {"site": "east"},
        "release": release,
        "dry_run": dry_run,
    }))
    .unwrap()
}

async fn add(desk: &AreaDesk, new: NewStation) -> serde_json::Value {
    let desk = desk.clone();
    let answer = tokio::task::spawn_blocking(move || desk.add_station_now(&new))
        .await
        .unwrap()
        .unwrap();
    data(&answer)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_adds_a_station_over_ssh_and_a_second_call_changes_nothing() {
    let Some(account) = Account::open() else {
        eprintln!("skipped: no sshd to start here, no machine ID, or the tests run as root");
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let release = release(root.path());
    let (state, source) = headquarters(root.path()).await;
    let desk = AreaDesk::new(state.clone(), ChargeScope::M, "M");
    let of_east = || {
        source
            .definitions(
                ConfigRecord::Station,
                &ConfigScope::Station("east".to_owned()),
            )
            .unwrap()
            .records
    };

    let planned = add(&desk, adding(&account, &release, true)).await;
    assert_eq!(planned["result"], "planned", "{planned:#}");
    assert!(of_east().is_empty() && !account.path("home/.config").exists());

    let added = add(&desk, adding(&account, &release, false)).await;
    assert_eq!(
        added["result"],
        "added",
        "{added:#}\n{}",
        account.read("log")
    );
    assert!(added["report"].is_string(), "{added:#}");
    let stations = state.intake.stations(Duration::MAX).unwrap();
    assert!(
        stations.iter().any(|known| known.station() == "east"),
        "it checks in"
    );
    // Its own record starts as the shared one, without what that says of another host.
    let record: serde_json::Value = serde_json::from_str(&of_east()[0].1.text()).unwrap();
    assert_eq!(record["scheduler"]["check_in"], 1, "{record}");
    assert_eq!(record["labels"]["site"], "east");
    assert_eq!(record["node"]["user_units"], true);
    assert!(record["node"]["station_unit"].is_null(), "{record}");
    let mode = std::fs::metadata(account.path("home/.config/ai6/ai6.cfg"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let acts = state.intake.list_audit_by_action(ACT_ACTION, 1000).unwrap();
    assert!(
        acts.iter().any(|act| act.target.contains("verb=install"))
            && acts.iter().all(|act| act.actor == "charge:m"),
        "{acts:?}"
    );

    let (files, calls, record) = (account.files(), account.read("calls"), of_east());
    let again = add(&desk, adding(&account, &release, false)).await;
    assert_eq!(again["result"], "unchanged", "{again:#}");
    assert!(again["report"].is_null());
    assert_eq!(account.files(), files);
    assert_eq!(account.read("calls"), calls);
    assert_eq!(of_east(), record);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_addition_that_stops_says_the_step_and_the_same_call_goes_on() {
    let Some(account) = Account::open() else {
        eprintln!("skipped: no sshd to start here, no machine ID, or the tests run as root");
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let release = release(root.path());
    let (state, _) = headquarters(root.path()).await;
    let desk = AreaDesk::new(state, ChargeScope::M, "M");
    // The service manager refuses at first.
    let manager = account.path("bin/systemctl");
    let works = std::fs::read(&manager).unwrap();
    std::fs::write(&manager, "#!/bin/sh\necho 'no manager' >&2\nexit 1\n").unwrap();
    let failed = add(&desk, adding(&account, &release, false)).await;
    assert_eq!(failed["result"], "failed", "{failed:#}");
    let why = failed["why"].as_str().unwrap();
    assert!(
        why.starts_with("service: ") && why.contains("no manager"),
        "{why}"
    );
    std::fs::write(&manager, works).unwrap();
    let added = add(&desk, adding(&account, &release, false)).await;
    assert_eq!(
        added["result"],
        "added",
        "{added:#}\n{}",
        account.read("log")
    );
    let step = |name: &str| {
        let steps = added["steps"].as_array().unwrap();
        steps.iter().find(|step| step["name"] == name).unwrap()["status"].clone()
    };
    assert_eq!(step("station record"), "ok", "{added:#}");
    assert_eq!(
        step("release"),
        "ok",
        "what was copied is not copied again: {added:#}"
    );
}
