//! `access = { sources = { … } }`: a Theater over provider libraries AI6 was not built with, served by a node the
//! Station makes for it. Bohío's ssh provider goes to an `sshd` of the test's own on loopback; the bench is a
//! library of this workspace that has a screen.
#![cfg(unix)]

#[path = "../src/test_binaries.rs"]
mod test_binaries;

use std::collections::BTreeMap;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agentic_host::exec::STDOUT;
use agentic_host::model::{ExecStart, OpenModel, ProgramSpec, TerminalOpen};
use ai6::RegistryBackend;
use ai6::directorates::m::theaters::{
    SourcesAccess, Theater, TheaterAccess, Theaters, TransportAccess,
};
use ai6::directorates::q::transport::{ReadSpec, RunSpec, TransportClient, WriteSpec};
use ai6::directorates::registry::store::FileRegistry;
use ai6::station::limits::StationLimits;
use ai6::station::node::theater::RegistryNodes;
use ai6::station::plugins::{PluginPolicy, Plugins};
use guatiao::Bytes;

const WAIT: Duration = Duration::from_secs(30);

/// The two libraries, each in a file of its own beside nothing else.
fn libraries() -> Vec<PathBuf> {
    ["ai6_test_bohio_ssh", "ai6_test_bohio_bench"]
        .map(|name| test_binaries::built_library(name).expect("the test library is built"))
        .to_vec()
}

/// Station `a`, with the libraries loaded.
struct Station {
    plugins: Plugins,
    registry: Arc<dyn RegistryBackend>,
    _dirs: [tempfile::TempDir; 2],
}

impl Station {
    fn new(limits: &StationLimits) -> Self {
        let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
        let registry: Arc<dyn RegistryBackend> =
            Arc::new(FileRegistry::builder(dirs[0].path()).build());
        let nodes = RegistryNodes::new(Arc::clone(&registry), "a", dirs[1].path())
            .with_timeout(Duration::from_secs(10));
        let plugins = PluginPolicy::new(None)
            .station_limits(limits)
            .scan(&libraries())
            .station_nodes(Arc::new(nodes));
        Self {
            plugins,
            registry,
            _dirs: dirs,
        }
    }

    fn reach(&self, id: &str, access: &TheaterAccess) -> TransportClient {
        self.plugins
            .theater_transport(id, access)
            .expect("building a transport contacts no host")
    }
}

/// `sources` as a Theater's record writes them.
fn written(sources: &str) -> TheaterAccess {
    let mut table: toml::Table = sources.parse().unwrap();
    let theater = table.remove("theater").unwrap()["lab"].clone();
    let record = ai6::StoredRecord::from_serde(&theater).unwrap();
    let theaters =
        Theaters::from_records([("lab".to_owned(), record)]).expect("the record is read");
    theaters.find("lab").expect("the Theater").access
}

fn bench(settings: &str) -> TheaterAccess {
    written(&format!(
        "[theater.lab.access.sources]\nterminal = [\"desk\"]\nexec = [\"desk\"]\nfs = [\"desk\"]\n\
         desktop = [\"desk\"]\n[theater.lab.access.sources.source.desk]\nprovider = \"bench\"\n{settings}"
    ))
}

fn shell(script: &str) -> RunSpec {
    RunSpec {
        argv: vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()],
        ..RunSpec::default()
    }
}

fn says(client: &TransportClient, script: &str) -> Result<String, String> {
    client
        .run(&shell(script))
        .map(|output| String::from_utf8_lossy(&output.stdout.0).trim().to_owned())
        .map_err(|error| error.message().to_owned())
}

/// Runs a command, moves a file each way and has a terminal echo a line, all on `client`'s machine; `folder` is one of
/// that machine.
fn does_what_a_theater_does(client: &TransportClient, folder: &Path) {
    let capabilities = client.probe().unwrap();
    assert!(
        capabilities.run && capabilities.files && capabilities.terminal,
        "{capabilities:?}"
    );
    assert_eq!(capabilities.os.as_deref(), Some(std::env::consts::OS));
    assert_eq!(says(client, "echo from-there").unwrap(), "from-there");

    let path = folder.join("carried").display().to_string();
    let bytes: Vec<u8> = (0..300_000_u32).map(|at| (at % 251) as u8).collect();
    client
        .write_file(&WriteSpec {
            path: path.clone(),
            data: Bytes(bytes.clone()),
            append: false,
            create_dirs: false,
        })
        .unwrap();
    assert!(
        std::fs::read(&path).unwrap() == bytes,
        "the file came whole"
    );
    let back = client
        .read_file(&ReadSpec {
            path,
            offset: 0,
            limit: 1 << 20,
        })
        .unwrap();
    assert!(back.data.0 == bytes, "the file came back whole");

    let host = client.environment().expect("a node is an environment");
    let mut open = TerminalOpen::default();
    open.program = Some(ProgramSpec::argv(["cat"]));
    let terminal = host.open_terminal(open).unwrap();
    terminal.write(b"typed-line\n").unwrap();
    let (mut seen, mut room, began) = (String::new(), [0; 4096], Instant::now());
    // The line the terminal echoes and the one the program answers.
    while seen.matches("typed-line").count() < 2 {
        assert!(began.elapsed() < WAIT, "the terminal said only {seen:?}");
        let count = terminal.read(&mut room, 500).unwrap();
        let count = usize::try_from(count).expect("the terminal is open");
        seen.push_str(&String::from_utf8_lossy(&room[..count]));
    }
    terminal.kill().unwrap();
}

/// An `sshd` that serves this account on loopback, with keys made for it.
struct Sshd {
    dir: tempfile::TempDir,
    port: u16,
    server: Child,
}

impl Sshd {
    /// `None` where the machine has no OpenSSH server to start.
    fn start() -> Option<Self> {
        let found = |paths: &[&str]| {
            let found = paths.iter().find(|path| Path::new(path).is_file());
            found.map(|path| (*path).to_owned())
        };
        let sshd = found(&["/usr/sbin/sshd", "/usr/local/sbin/sshd"])?;
        let sftp = found(&[
            "/usr/lib/openssh/sftp-server",
            "/usr/libexec/openssh/sftp-server",
            "/usr/libexec/sftp-server",
        ])?;
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).display().to_string();
        for key in ["host", "client"] {
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f", &at(key)])
                .status()
                .ok()?;
            assert!(made.success(), "ssh-keygen");
        }
        std::fs::copy(at("client.pub"), at("authorized")).unwrap();
        std::fs::set_permissions(at("authorized"), std::fs::Permissions::from_mode(0o600)).unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|taken| taken.local_addr())
            .unwrap()
            .port();
        let config = format!(
            "ListenAddress 127.0.0.1:{port}\nHostKey {}\nAuthorizedKeysFile {}\nPidFile none\nUsePAM no\n\
             StrictModes no\nPasswordAuthentication no\nMaxSessions 100\nMaxStartups 100\nSubsystem sftp {sftp}\n",
            at("host"),
            at("authorized"),
        );
        std::fs::write(at("config"), config).unwrap();
        let server = Command::new(sshd)
            .args(["-D", "-e", "-f", &at("config")])
            .stdin(Stdio::null())
            .stderr(std::fs::File::create(at("log")).unwrap())
            .spawn()
            .unwrap();
        let mut started = Self { dir, port, server };
        let began = Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(
                started.server.try_wait().unwrap().is_none() && began.elapsed() < WAIT,
                "sshd did not start: {}",
                std::fs::read_to_string(started.dir.path().join("log")).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Some(started)
    }

    fn path(&self, name: &str) -> String {
        self.dir.path().join(name).display().to_string()
    }

    fn user() -> String {
        let id = Command::new("id").arg("-un").output().unwrap();
        String::from_utf8(id.stdout).unwrap().trim().to_owned()
    }

    fn known_hosts(&self) -> String {
        let key = std::fs::read_to_string(self.path("host.pub")).unwrap();
        let file = self.path("known_hosts");
        std::fs::write(&file, format!("[127.0.0.1]:{} {key}", self.port)).unwrap();
        file
    }

    /// The machine as a source of the loaded library.
    fn sources(&self) -> TheaterAccess {
        written(&format!(
            "[theater.lab.access.sources]\nterminal = [\"gw\"]\nexec = [\"gw\"]\nfs = [\"gw\"]\n\
             [theater.lab.access.sources.source.gw]\nprovider = \"ssh\"\nhost = \"127.0.0.1\"\nport = {}\n\
             user = \"{}\"\nidentity = \"{}\"\nknown_hosts = \"{}\"\nagent = false\n",
            self.port,
            Self::user(),
            self.path("client"),
            self.known_hosts(),
        ))
    }

    /// The same machine by the transport of today.
    fn transport(&self) -> TheaterAccess {
        let mut access = TransportAccess::new("ssh");
        access.config = access
            .config
            .with("host", "127.0.0.1")
            .with("port", i64::from(self.port))
            .with("user", Self::user().as_str())
            .with("identity", self.path("client").as_str())
            .with("known_hosts", self.known_hosts().as_str())
            .with("agent", false);
        TheaterAccess::Transport(access)
    }
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

#[test]
fn a_theater_over_a_loaded_ssh_library_runs_moves_files_and_opens_a_terminal() {
    let Some(far) = Sshd::start() else {
        eprintln!("skipped: this machine has no sshd");
        return;
    };
    let station = Station::new(&StationLimits::default());
    let client = station.reach("lab", &far.sources());
    does_what_a_theater_does(&client, far.dir.path());
    // It came over ssh, and not from this machine's own programs.
    let over = says(&client, "echo \"$SSH_CONNECTION\"").unwrap();
    assert!(over.contains(&far.port.to_string()), "{over:?}");

    let acts = station
        .registry
        .list_audit_by_action("station.host.act", 50)
        .unwrap();
    assert!(
        acts.iter().any(|record| record.actor == "station:a"
            && record.target.contains("echo from-there")
            && record.target.contains(" theater=lab ")),
        "each act is audited by its Theater: {acts:?}"
    );
}

#[test]
fn a_theater_over_a_library_with_a_screen_does_the_same_and_the_libraries_are_loaded_once() {
    let station = Station::new(&StationLimits::default());
    let folder = tempfile::tempdir().unwrap();
    let one = station.reach("one", &bench(""));
    does_what_a_theater_does(&one, folder.path());
    does_what_a_theater_does(&station.reach("two", &bench("")), folder.path());

    let scan = station.plugins.scan_summary();
    assert_eq!(scan.loaded.len(), 2, "{scan:?}");
    assert!(
        scan.skipped.is_empty() && scan.failed.is_empty(),
        "{scan:?}"
    );
    // What the form offers a person comes from the library: its kinds and its settings.
    let entry = station
        .plugins
        .catalog()
        .into_iter()
        .find(|entry| entry.id == "bench")
        .expect("the catalog lists the bench");
    for kind in ["bohio_source", "bohio_desktop", "bohio_exec"] {
        assert!(
            entry.kinds.iter().any(|has| has == kind),
            "{:?}",
            entry.kinds
        );
    }
    assert!(entry.schema.is_some());
}

#[test]
fn a_capability_no_list_names_is_not_offered_and_never_falls_to_this_machine() {
    let station = Station::new(&StationLimits::default());
    let files_only = written(
        "[theater.lab.access.sources]\nfs = [\"desk\"]\n\
         [theater.lab.access.sources.source.desk]\nprovider = \"bench\"\n",
    );
    let client = station.reach("lab", &files_only);
    let capabilities = client.probe().unwrap();
    assert!(capabilities.files, "{capabilities:?}");
    assert!(
        !capabilities.run && !capabilities.terminal,
        "{capabilities:?}"
    );
    assert!(client.run(&shell("true")).is_err());
}

#[test]
fn a_provider_that_is_not_loaded_is_named_with_those_that_are() {
    let station = Station::new(&StationLimits::default());
    let unknown = written(
        "[theater.lab.access.sources]\nexec = [\"x\"]\n\
         [theater.lab.access.sources.source.x]\nprovider = \"nowhere\"\n",
    );
    let why = station
        .plugins
        .theater_transport("lab", &unknown)
        .err()
        .expect("no such provider");
    assert!(
        why.contains("nowhere") && why.contains("bench") && why.contains("ssh"),
        "{why}"
    );
}

#[test]
fn a_burst_of_commands_past_a_nodes_usual_limit_is_not_refused_and_the_theaters_own_is() {
    let station = Station::new(&StationLimits::default());
    let client = station.reach("lab", &bench(""));
    let host = client.environment().unwrap();
    let burst = |count: usize| {
        (0..count).try_for_each(|_| {
            let program = host.start(ExecStart::argv(["true"]))?;
            let mut room = [0; 16];
            while program.read(STDOUT, &mut room, 5_000)? >= 0 {}
            program.wait(5_000).map(drop)
        })
    };
    let usual = bohio::config::LinkConfig::default().max_opens_per_minute as usize;
    burst(usual + 50).expect("more commands than a node's own default lets a peer start");

    let mut limits = StationLimits::default();
    limits.transports.sources_opens_per_minute = 20;
    let station = Station::new(&limits);
    let client = station.reach("lab", &bench(""));
    let host = client.environment().unwrap();
    let refused = (0..60).any(|_| host.start(ExecStart::argv(["true"])).is_err());
    assert!(refused, "the setting is the limit");
}

/// The middle and the slow end of `each`, in milliseconds.
fn spread(mut each: Vec<f64>) -> String {
    each.sort_by(f64::total_cmp);
    format!(
        "p50 {:.2} ms, p95 {:.2} ms",
        each[each.len() / 2],
        each[each.len() * 95 / 100]
    )
}

/// What a command, a file of 100 MB each way and an echo cost through a node made here, beside the ssh transport to the
/// same `sshd`. Written to standard error.
#[test]
#[ignore = "a measurement"]
fn what_a_made_node_costs_beside_ssh() {
    let far = Sshd::start().expect("an sshd");
    let station = Station::new(&StationLimits::default());
    let data: Vec<u8> = (0..100_000_000_u32).map(|at| (at % 251) as u8).collect();
    let ways = BTreeMap::from([
        ("bench, made node", bench("")),
        ("ssh, made node", far.sources()),
        ("ssh, transport", far.transport()),
    ]);
    for (name, access) in ways {
        let client = station.reach("lab", &access);
        says(&client, "true").unwrap();
        let host = client.environment().unwrap();
        let timed = |count: usize, act: &dyn Fn()| {
            spread(
                (0..count)
                    .map(|_| {
                        let at = Instant::now();
                        act();
                        at.elapsed().as_secs_f64() * 1e3
                    })
                    .collect(),
            )
        };
        let command = timed(100, &|| {
            let program = host.start(ExecStart::argv(["true"])).unwrap();
            let mut room = [0; 16];
            while program.read(STDOUT, &mut room, 5_000).unwrap() >= 0 {}
            program.wait(5_000).unwrap();
        });
        let rate = |at: Instant| data.len() as f64 / 1e6 / at.elapsed().as_secs_f64();
        let folder = host
            .open_dir(&far.dir.path().display().to_string())
            .unwrap();
        let open = OpenModel::default().write(true).create(true).truncate(true);
        let at = Instant::now();
        let file = folder.open_file("big", open).unwrap();
        for (part, bytes) in data.chunks(1 << 20).enumerate() {
            assert_eq!(
                file.write_at((part << 20) as u64, bytes).unwrap(),
                bytes.len() as u64
            );
        }
        drop(file);
        let there = rate(at);
        let (file, at) = (
            folder.open_file("big", OpenModel::read_only()).unwrap(),
            Instant::now(),
        );
        let (mut room, mut offset) = (vec![0; 1 << 20], 0);
        loop {
            let count = usize::try_from(file.read_at(offset as u64, &mut room).unwrap()).unwrap();
            if count == 0 {
                break;
            }
            assert!(room[..count] == data[offset..offset + count]);
            offset += count;
        }
        assert_eq!(offset, data.len());
        let back = rate(at);
        let mut open = TerminalOpen::default();
        open.program = Some(ProgramSpec::argv(["cat"]));
        let terminal = host.open_terminal(open).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let mut room = [0; 256];
        let echo = timed(200, &|| {
            let mut room = [0; 256];
            terminal.write(b"x").unwrap();
            while terminal.read(&mut room, 5_000).unwrap() == 0 {}
        });
        while terminal.read(&mut room, 10).unwrap() > 0 {}
        terminal.kill().unwrap();
        eprintln!(
            "{name}: command {command}; 100 MB there {there:.0} MB/s, back {back:.0} MB/s; echo {echo}"
        );
    }
}

#[test]
fn a_changed_record_makes_a_node_of_its_own_and_what_runs_goes_on() {
    let station = Station::new(&StationLimits::default());
    let logs = tempfile::tempdir().unwrap();
    let log = |name: &str| logs.path().join(name).display().to_string();
    let settings = |name: &str| bench(&format!("log = \"{}\"\n", log(name)));
    let before = station.reach("lab", &settings("first"));
    let running = before
        .environment()
        .unwrap()
        .start(ExecStart::argv(["cat"]).stdin(true))
        .unwrap();
    let after = station.reach("lab", &settings("second"));
    says(&after, "true").unwrap();
    assert!(
        Path::new(&log("second")).exists(),
        "the new settings are used"
    );
    drop(before);
    running.write(b"still").unwrap();
    let mut room = [0; 16];
    let began = Instant::now();
    let count = loop {
        let count = running.read(STDOUT, &mut room, 1_000).unwrap();
        assert!(began.elapsed() < WAIT && count >= 0);
        if count > 0 {
            break usize::try_from(count).unwrap();
        }
    };
    assert_eq!(&room[..count], b"still");
}

#[test]
fn a_literal_in_a_field_the_provider_calls_a_secret_is_refused_without_being_quoted() {
    let station = Station::new(&StationLimits::default());
    let why = station
        .plugins
        .theater_transport("lab", &bench("token = \"typed-in\"\n"))
        .err()
        .expect("a literal secret");
    assert!(why.contains("source.desk.token"), "{why}");
    assert!(!why.contains("typed-in"), "{why}");
}

#[test]
fn this_machine_is_never_a_source() {
    let of = |provider: &str| {
        Theater::new(
            "lab",
            TheaterAccess::Sources(SourcesAccess::new(
                ai6::ChosenSettings::from_serde(
                    &format!("exec = [\"x\"]\n[source.x]\nprovider = \"{provider}\"\n")
                        .parse::<toml::Table>()
                        .unwrap(),
                )
                .unwrap(),
            )),
        )
    };
    assert!(Theaters::default().insert(of("bench")).is_ok());
    for own in ["native", "bohio-native"] {
        let why = Theaters::default().insert(of(own)).unwrap_err().to_string();
        assert!(why.contains("`local`"), "{why}");
    }
}
