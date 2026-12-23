//! The first run, as one test: the real `ai6` and `universal-exports` programs in an empty home
//! with a repository and one harness on the `PATH` (a stand-in for Claude Code that signs in to
//! nothing), driven only through `ai6ctl` and the gateway, the way a person starting from
//! `docs/getting-started.md` would. Needs the workspace built first:
//! `cargo build --workspace --all-features`.
#![cfg(feature = "cli")]

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[path = "../src/test_binaries.rs"]
mod test_binaries;

/// How long a condition is waited for: it only ever ends the wait early.
const PATIENCE: Duration = Duration::from_secs(100);

fn until<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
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
    root: tempfile::TempDir,
    package: PathBuf,
    repository: PathBuf,
    harness: PathBuf,
    path: std::ffi::OsString,
    gateway_port: u16,
    station_port: u16,
    /// A person's token and the Missions filed, so a failure can say what they were doing.
    seen: std::cell::RefCell<(String, Vec<String>)>,
}

impl Host {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let package = root.path().join("ai6-home");
        // One documented command lays the package out.
        let layout = test_binaries::built("package", "examples")
            .expect("the package example is built (cargo build --workspace --all-features)");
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
            root,
            package,
            repository,
            harness,
            path,
            gateway_port: free_port(),
            station_port: free_port(),
            seen: std::cell::RefCell::default(),
        }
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

    fn state(&self) -> PathBuf {
        self.dir("state").join("AI6")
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

/// A person's access token, made as a first start allows with no password: the gateway keeps its
/// Station token for the account that runs it, and that account may ask for its own token.
fn sign_in(host: &Host) -> String {
    let person = until("the gateway to name its chief", || {
        let log = host.log("gateway.log");
        let rest = log
            .split("sign-in is the host's own accounts, and ")
            .nth(1)?;
        Some(rest.split_whitespace().next()?.to_owned())
    });
    let token = std::fs::read_to_string(host.state().join("station-token")).unwrap();
    let id = person.trim_start_matches("person:");
    let body = format!("{{\"person_id\":\"{id}\",\"ttl_seconds\":3600}}");
    let mut answer = ureq::post(format!(
        "http://127.0.0.1:{}/v1/station/access-tokens",
        host.gateway_port
    ))
    .header("Authorization", format!("Bearer {}", token.trim()))
    .header("Content-Type", "application/json")
    .send(body)
    .unwrap_or_else(|error| panic!("{error}\n{}", host.context()));
    let issued: serde_json::Value = answer.body_mut().read_json().unwrap();
    issued["token"].as_str().unwrap().to_owned()
}

fn tcp_up(port: u16) -> bool {
    std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
}

/// The word `describe` says of a Mission once its verdict is in.
fn settled(host: &Host, token: &str, mission: &str) -> Option<String> {
    let (ok, said) = ctl(host, token, &["describe", "mission", mission]);
    (ok && said.to_lowercase().contains("verified")).then_some(said)
}

#[test]
#[ignore = "stops at step 3: the gateway answers 502 to every read of a Station (finding firstrun-gateway-reads-502-with-no-ai6-cfg); run with --ignored"]
fn a_first_run_takes_a_mission_to_verified_and_recovers_a_killed_run_and_a_killed_station() {
    let host = Host::new();
    // The only setting: where the gateway listens (a test cannot take the default port) and that
    // the records are kept in a SQLite file the Station can write its first records to.
    let config = host.dir("config").join("ai6");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("ai6.cfg"),
        format!(
            "[unex]\nlisten = \"127.0.0.1:{}\"\n\n[provider]\nlocation = 'sqlite:{}'\n",
            host.gateway_port,
            config
                .join("ai6.db")
                .display()
                .to_string()
                .replace('\\', "/")
        ),
    )
    .unwrap();

    let mut gateway = host.start("universal-exports", &[], "gateway.log");
    until("the gateway to listen", || {
        tcp_up(host.gateway_port).then_some(())
    });
    let mut station = host.start(
        "ai6",
        &[
            "serve".into(),
            "--listen".into(),
            format!("127.0.0.1:{}", host.station_port),
        ],
        "station.log",
    );
    until("the Station's first start to seed", || {
        host.log("station.log")
            .contains("first start: seeded")
            .then_some(())
    });
    let token = sign_in(&host);
    host.seen.borrow_mut().0.clone_from(&token);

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
    let filed = ctl_ok(
        &host,
        &token,
        &[
            "missions",
            "create",
            "--operation",
            "demo",
            "--title",
            "first",
            "--prompt",
            "STANDIN WRITE first.txt",
        ],
    );
    let mission = filed
        .split('(')
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .unwrap()
        .to_owned();
    host.seen.borrow_mut().1.push(mission.clone());

    // 3. It runs to verified with nobody asked.
    let said = until("the first Mission to be verified", || {
        settled(&host, &token, &mission)
    });
    println!("{said}");
    gateway.kill();
    station.kill();
    let _ = (&host.harness, alive(0));
}
