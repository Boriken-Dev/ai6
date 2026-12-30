//! The first run, as one test: the real `ai6` and `universal-exports` programs in an empty home
//! with a repository and one harness on the `PATH` (a stand-in for Claude Code that signs in to
//! nothing), driven only through `ai6ctl` and the gateway, the way a person starting from
//! `docs/getting-started.md` would. Needs the workspace built first:
//! `cargo build --workspace --all-features --lib --bins --examples`.
//!
//! One walk, run on each store the Registry can be kept in: SQLite, a directory of files, and
//! PostgreSQL when `AI6_TEST_POSTGRES_URL` names a server whose user may create schemas.
#![cfg(feature = "cli")]

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use ai6::directorates::registry::backend;

#[path = "../src/test_binaries.rs"]
mod test_binaries;

/// Where a walk's Registry is kept.
#[derive(Clone, Copy)]
enum Store {
    Sqlite,
    Files,
    Postgres,
}

const POSTGRES_URL_ENV: &str = "AI6_TEST_POSTGRES_URL";

/// How long a condition is waited for: it only ever ends the wait early.
const PATIENCE: Duration = Duration::from_secs(100);

fn until<T>(host: &Host, what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(value) = ready() {
            return value;
        }
        if Instant::now() >= deadline {
            // What the gateway says now, while it and the Station still run.
            eprintln!("{}", host.context());
            panic!("timed out waiting for {what}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn kill_pid(pid: u32) {
    #[cfg(unix)]
    let mut command = {
        let mut command = Command::new("kill");
        command.args(["-9", &pid.to_string()]);
        command
    };
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("taskkill");
        command.args(["/F", "/PID", &pid.to_string()]);
        command
    };
    let _ = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(windows)]
    {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains(&pid.to_string()))
    }
}

/// A program this test started, ended when dropped so a failed test leaves none running.
struct Running(Child);

impl Running {
    fn kill(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The host: an empty home, the laid-out package, a repository and a `PATH` with a harness on it.
struct Host {
    package: PathBuf,
    repository: PathBuf,
    harness: PathBuf,
    path: std::ffi::OsString,
    gateway_port: u16,
    station_port: u16,
    /// A person's token and the Missions filed, so a failure can say what they were doing.
    seen: std::cell::RefCell<(String, Vec<String>)>,
    /// The UIDs of the Missions filed.
    filed: std::cell::RefCell<Vec<String>>,
    /// The two programs of the package, owned here so that a failed wait is described (below)
    /// while they still run, before they are ended.
    began: Instant,
    said: std::cell::RefCell<std::collections::BTreeMap<String, String>>,
    gateway: std::cell::RefCell<Option<Running>>,
    station: std::cell::RefCell<Option<Running>>,
    /// Dropped after the programs that use them.
    schema: Option<coqui_db::testing::TestSchema>,
    root: tempfile::TempDir,
}

impl Host {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let package = root.path().join("ai6-home");
        // One documented command lays the package out.
        let layout = test_binaries::built("package", "examples")
            .expect("the package example is built (cargo build --workspace --all-features --lib --bins --examples)");
        let made = Command::new(layout).arg(&package).output().unwrap();
        assert!(
            made.status.success(),
            "package: {}",
            String::from_utf8_lossy(&made.stderr)
        );
        // The one harness on the PATH: the stand-in, under the name of Claude Code's program.
        let harness = root.path().join("harness");
        std::fs::create_dir_all(&harness).unwrap();
        let standin =
            test_binaries::built("standin_claude", "examples").expect("the stand-in is built");
        let program = harness.join(format!("claude{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(&standin, &program).unwrap();
        // The repository the Operation is registered for.
        let repository = root.path().join("repository");
        std::fs::create_dir_all(&repository).unwrap();
        std::fs::write(repository.join("README.md"), "a project\n").unwrap();
        for args in [
            &["init", "--quiet", "--initial-branch=main"][..],
            &["add", "--all"],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "--quiet",
                "-m",
                "start",
            ],
        ] {
            let status = Command::new("git")
                .arg("-C")
                .arg(&repository)
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        }
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(harness.clone()).chain(std::env::split_paths(&inherited)),
        )
        .unwrap();
        for directory in ["home", "config", "state"] {
            std::fs::create_dir_all(root.path().join(directory)).unwrap();
        }
        Self {
            package,
            repository,
            harness,
            path,
            gateway_port: free_port(),
            station_port: free_port(),
            seen: std::cell::RefCell::default(),
            began: Instant::now(),
            said: std::cell::RefCell::default(),
            gateway: std::cell::RefCell::default(),
            station: std::cell::RefCell::default(),
            filed: std::cell::RefCell::default(),
            schema: None,
            root,
        }
    }

    /// Writes the bootstrap file as a person who wants `store` writes it, and answers where the
    /// Registry then is; `None` for PostgreSQL with no server named. The gateway's `listen` is
    /// there only because a test cannot take the default port.
    fn keep_in(&mut self, store: Store) -> Option<String> {
        let config = self.dir("config").join("ai6");
        std::fs::create_dir_all(&config).unwrap();
        let absolute = |path: PathBuf| path.display().to_string().replace('\\', "/");
        let database = format!("sqlite:{}", absolute(config.join("ai6.db")));
        let (provider, registry) = match store {
            Store::Sqlite => (database, None),
            // A directory of configuration files takes no change, so a first start could write
            // nothing there: the configuration stays in the database, the Registry in files.
            Store::Files => (database, Some(absolute(self.dir("registry")))),
            Store::Postgres => {
                let server = std::env::var(POSTGRES_URL_ENV)
                    .ok()
                    .filter(|url| !url.trim().is_empty())?;
                let schema = coqui_db::testing::TestSchema::create(&server)
                    .unwrap_or_else(|error| panic!("{POSTGRES_URL_ENV} cannot be used: {error}"));
                let location = schema.location().as_str().to_owned();
                self.schema = Some(schema);
                (location, None)
            }
        };
        let mut file = format!(
            "[unex]\nlisten = \"127.0.0.1:{}\"\n\n[provider]\nlocation = '{provider}'\n",
            self.gateway_port
        );
        if let Some(directory) = &registry {
            file.push_str(&format!("\n[registry]\nlocation = '{directory}'\n"));
        }
        std::fs::write(config.join("ai6.cfg"), file).unwrap();
        Some(registry.unwrap_or(provider))
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    /// A command of the package, in this host's home and nowhere else.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(
            self.package
                .join("bin")
                .join(format!("{program}{}", std::env::consts::EXE_SUFFIX)),
        );
        command
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", self.dir("home"))
            .env("USERPROFILE", self.dir("home"))
            .env("XDG_CONFIG_HOME", self.dir("config"))
            .env("XDG_STATE_HOME", self.dir("state"))
            .stdin(Stdio::null());
        for variable in ["USER", "USERNAME", "LOGNAME", "SYSTEMROOT", "TEMP", "TMP"] {
            if let Some(value) = std::env::var_os(variable) {
                command.env(variable, value);
            }
        }
        command
    }

    fn start(&self, program: &str, args: &[String], log: &str) -> Running {
        let file = std::fs::File::create(self.dir(log)).unwrap();
        Running(
            self.command(program)
                .args(args)
                .stdout(file.try_clone().unwrap())
                .stderr(file)
                .spawn()
                .expect("the program starts"),
        )
    }

    /// Says each new thing `describe` says of a Mission, with the second it was first said at, so
    /// that a wait that ends badly shows how the Mission moved.
    fn note(&self, mission: &str, said: &str) {
        let line = said.lines().take(3).collect::<Vec<_>>().join(" / ");
        let mut seen = self.said.borrow_mut();
        if seen.get(mission) != Some(&line) {
            eprintln!("[{:>3}s] {mission}: {line}", self.began.elapsed().as_secs());
            seen.insert(mission.to_owned(), line);
        }
    }

    fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir(name)).unwrap_or_default()
    }

    fn standin_log(&self) -> String {
        std::fs::read_to_string(self.harness.join("standin-state").join("log.txt"))
            .unwrap_or_default()
    }

    /// Every process the stand-in was started as.
    fn harness_pids(&self) -> Vec<u32> {
        self.standin_log()
            .lines()
            .filter(|line| line.contains("] start "))
            .filter_map(|line| line.strip_prefix('[')?.split(']').next()?.parse().ok())
            .collect()
    }

    /// The processes the stand-in was started as for a Mission's Run: not a charge's, which the
    /// Station keeps for as long as it runs to wake it again.
    fn run_harness_pids(&self) -> Vec<u32> {
        let log = self.standin_log();
        self.harness_pids()
            .into_iter()
            .filter(|pid| {
                !log.lines().any(|line| {
                    line.starts_with(&format!("[{pid}] <-")) && line.contains(" wakes for ")
                })
            })
            .collect()
    }

    /// What a failed wait shows: the logs of both programs and what the harness was asked.
    fn context(&self) -> String {
        let (token, missions) = self.seen.borrow().clone();
        let described: String = missions
            .iter()
            .map(|mission| {
                format!(
                    "--- describe {mission}\n{}\n",
                    ctl(self, &token, &["describe", "mission", mission]).1
                )
            })
            .collect();
        let health = ctl(self, &token, &["health"]).1;
        let operation = ctl(self, &token, &["describe", "operation", "demo"]).1;
        format!(
            "{described}--- health\n{health}\n--- operation\n{operation}\n--- gateway.log\n{}\n--- station.log\n{}\n--- stand-in\n{}",
            self.log("gateway.log"),
            self.log("station.log"),
            self.standin_log()
        )
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("{}", self.context());
        }
        for pid in self.harness_pids() {
            kill_pid(pid);
        }
    }
}

/// The text a command printed, with success.
fn ctl(host: &Host, token: &str, args: &[&str]) -> (bool, String) {
    let output = host
        .command("ai6ctl")
        .arg("--server")
        .arg(format!("http://127.0.0.1:{}", host.gateway_port))
        .args(["--timeout", "20"])
        .args(args)
        .env("UNEX_ACCESS_TOKEN", token)
        .output()
        .expect("ai6ctl starts");
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

fn ctl_ok(host: &Host, token: &str, args: &[&str]) -> String {
    let (ok, said) = ctl(host, token, args);
    assert!(ok, "ai6ctl {args:?}: {said}\n{}", host.context());
    said
}

/// A person's access token, signed in as a first start allows with no password: the one command
/// of `docs/getting-started.md`, which asks the gateway with the owner-only token file only the
/// account that runs it can read.
fn sign_in(host: &Host) -> String {
    until(host, "the gateway to name its chief", || {
        host.log("gateway.log")
            .contains("(the account running the gateway) is chief")
            .then_some(())
    });
    let output = host
        .command("ai6ctl")
        .arg("--server")
        .arg(format!("http://127.0.0.1:{}", host.gateway_port))
        .args(["login", "--first-start"])
        .output()
        .expect("ai6ctl starts");
    assert!(
        output.status.success(),
        "ai6ctl login --first-start: {}{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        host.context()
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn tcp_up(port: u16) -> bool {
    std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
}

/// What `ai6ctl describe` says of a Mission that was verified: its state line (`STATE HANDLE
/// done, done`) and the verdict of the charge that read its work (`VERDICT confirmed`).
fn settled(host: &Host, token: &str, mission: &str) -> Option<String> {
    let (ok, said) = ctl(host, token, &["describe", "mission", mission]);
    host.note(mission, &said);
    (ok && said.contains("VERDICT") && said.contains("done")).then_some(said)
}

/// A Mission filed as a person files one: the Operation, a title and what to do. Answers its UID.
fn file_mission(host: &Host, token: &str, title: &str, prompt: &str) -> String {
    let filed = ctl_ok(
        host,
        token,
        &[
            "missions",
            "create",
            "--operation",
            "demo",
            "--title",
            title,
            "--prompt",
            prompt,
        ],
    );
    // The handle (`demo-1`) is what a person types; the UID in brackets names the Mission as well.
    let mission = filed
        .split_whitespace()
        .next()
        .unwrap_or_else(|| panic!("no Mission handle in {filed:?}"))
        .to_owned();
    eprintln!("filed: {filed}");
    let uid = filed
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .unwrap_or_else(|| panic!("no Mission UID in {filed:?}"))
        .0;
    host.filed.borrow_mut().push(uid.to_owned());
    host.seen.borrow_mut().1.push(mission.clone());
    mission
}

/// The process of the stand-in that stopped where it was for `file`, once it has said so.
fn stopped_run(host: &Host, file: &str) -> u32 {
    let pid = host
        .harness
        .join("standin-state")
        .join(format!("{file}.pid"));
    until(host, &format!("the run working on {file} to start"), || {
        std::fs::read_to_string(&pid).ok()?.trim().parse().ok()
    })
}

/// The work is where the Operation says: a branch of the repository it was registered for.
fn assert_committed(host: &Host, file: &str) {
    let work = Command::new("git")
        .arg("-C")
        .arg(&host.repository)
        .args(["log", "--all", "--name-only", "--format="])
        .output()
        .unwrap();
    let work = String::from_utf8_lossy(&work.stdout).into_owned();
    assert!(
        work.lines().any(|held| held == file),
        "the repository holds no {file} on any branch: {work:?}"
    );
}

#[test]
fn a_first_run_verifies_and_recovers_on_sqlite() {
    walk(Store::Sqlite);
}

#[test]
fn a_first_run_verifies_and_recovers_on_the_file_registry() {
    walk(Store::Files);
}

#[test]
fn a_first_run_verifies_and_recovers_on_postgres() {
    walk(Store::Postgres);
}

/// The first run with its records in `store`: a Mission verified, a killed Run and a killed
/// Station recovered.
fn walk(store: Store) {
    let began = Instant::now();
    let mut host = Host::new();
    let Some(registry) = host.keep_in(store) else {
        eprintln!("skipped the first run on PostgreSQL: {POSTGRES_URL_ENV} is not set");
        return;
    };
    let station_args = [
        "serve".to_owned(),
        "--listen".to_owned(),
        format!("127.0.0.1:{}", host.station_port),
    ];

    // 1. The first start writes its Agent and its charges, and says nothing a person must act on.
    *host.gateway.borrow_mut() = Some(host.start("universal-exports", &[], "gateway.log"));
    until(&host, "the gateway to listen", || {
        tcp_up(host.gateway_port).then_some(())
    });
    *host.station.borrow_mut() = Some(host.start("ai6", &station_args, "station.log"));
    until(&host, "the Station's first start to seed", || {
        host.log("station.log")
            .contains("first start: seeded")
            .then_some(())
    });
    let token = sign_in(&host);
    host.seen.borrow_mut().0.clone_from(&token);
    // A first start with no configuration says nothing a person has to act on: the node has the
    // Registry it reads, and a gateway with no signing key has nothing to sign.
    for (log, said) in [
        ("station.log", "no Registry is configured"),
        ("gateway.log", "was not checked"),
    ] {
        let text = host.log(log);
        assert!(!text.contains(said), "{log} says {said:?}\n{text}");
    }

    // 2. The person registers an Operation for the repository and files a Mission.
    ctl_ok(
        &host,
        &token,
        &[
            "set",
            "operation",
            "demo",
            "name=demo",
            &format!(
                "path={}",
                host.repository.display().to_string().replace('\\', "/")
            ),
        ],
    );
    let first = file_mission(&host, &token, "first", "STANDIN WRITE first.txt");

    // 3. It runs to verified with nobody asked, and its work is where the Operation says.
    until(&host, "the first Mission to be verified", || {
        settled(&host, &token, &first)
    });
    assert_committed(&host, "first.txt");

    // 4. A second Mission: its Run is killed in the middle and it recovers by itself.
    let second = file_mission(
        &host,
        &token,
        "second",
        "STANDIN WRITE second.txt STANDIN HANG",
    );
    kill_pid(stopped_run(&host, "second.txt"));
    until(
        &host,
        "the second Mission to recover and be verified",
        || settled(&host, &token, &second),
    );
    // The stand-in ends a turn of its own when it is resumed: the Mission ends at the work, not there.
    assert_committed(&host, "second.txt");

    // 5. A third: the Station is killed in the middle; started again, it goes on.
    let third = file_mission(
        &host,
        &token,
        "third",
        "STANDIN WRITE third.txt STANDIN HANG",
    );
    let stopped = stopped_run(&host, "third.txt");
    host.station.borrow_mut().take();
    *host.station.borrow_mut() = Some(host.start("ai6", &station_args, "station2.log"));
    kill_pid(stopped);
    until(&host, "the third Mission to go on and be verified", || {
        settled(&host, &token, &third)
    });
    assert_committed(&host, "third.txt");

    // 6. Nothing is left behind.
    for mission in [&first, &second, &third] {
        let operation = ctl_ok(&host, &token, &["describe", "mission", mission]);
        assert!(!operation.contains("BLOCKED"), "{mission}: {operation}");
    }
    let reports = ctl_ok(
        &host,
        &token,
        &[
            "reports",
            "list",
            "--scope",
            "operation:demo",
            "--state",
            "open",
        ],
    );
    assert!(!reports.contains("open"), "a Report is open: {reports}");
    let held = ctl_ok(
        &host,
        &token,
        &["held-briefs", "summary", "--operation", "demo"],
    );
    assert_eq!(held.lines().count(), 1, "a brief is held: {held}");
    for pid in host.run_harness_pids() {
        until(&host, &format!("the stand-in {pid} to be gone"), || {
            (!alive(pid)).then_some(())
        });
    }

    // 7. The records are in the store the walk was given.
    let registry = backend::open(&registry).unwrap();
    let seeded = registry.list_audit_by_action("config.seeded", 10).unwrap();
    assert!(!seeded.is_empty(), "no audit row of the first start");
    for uid in host.filed.borrow().iter() {
        let runs = registry.mission_runs(uid).unwrap();
        assert!(!runs.is_empty(), "no Run record of the Mission {uid}");
    }
    eprintln!("the walk took {:.1}s", began.elapsed().as_secs_f64());
}
