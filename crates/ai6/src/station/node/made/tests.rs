use std::sync::atomic::AtomicBool;

use agentic_host::Environment;
use agentic_host::exec::STDOUT;
use agentic_host::model::ExecStart;

use super::*;
use crate::directorates::m::config::{ConfigRecord, StoredRecord};
use crate::directorates::m::policies::facts::RecordFacts;
use crate::directorates::m::roster::Roster;
use crate::directorates::m::theaters::{TheaterAccess, Theaters};
use crate::directorates::registry::store::FileRegistry;
use crate::station::limits::StationLimits;
use crate::station::node::theater::{RegistryNodes, StationHost, StationNodes};
use crate::station::plugins::{PluginPolicy, Plugins, RecordSecrets};

const PLANTED: &str = "planted-door-code";

/// The secrets of a Station: what `door` reads now, and how it is read.
#[derive(Default)]
struct Door {
    code: Mutex<Option<String>>,
    asked: AtomicUsize,
    /// A reading ends only once this many were begun.
    together: AtomicUsize,
    /// Readings do not end while this stands.
    stuck: AtomicBool,
}

impl Door {
    fn opened_by(code: &str) -> Self {
        Self {
            code: Mutex::new(Some(code.to_owned())),
            ..Self::default()
        }
    }

    fn set(&self, code: Option<&str>) {
        *self.code.lock().unwrap() = code.map(str::to_owned);
    }
}

impl RecordSecrets for Door {
    fn read(
        &self,
        reference: &SecretRef,
        record: (ConfigRecord, &str),
    ) -> Result<Zeroizing<String>, String> {
        assert_eq!(record, (ConfigRecord::Theater, "lab"));
        assert!(format!("{reference:?}").contains("door"));
        self.asked.fetch_add(1, Ordering::SeqCst);
        while self.stuck.load(Ordering::SeqCst)
            || self.asked.load(Ordering::SeqCst) < self.together.load(Ordering::SeqCst)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let code = self.code.lock().unwrap().clone();
        code.map(Zeroizing::new)
            .ok_or_else(|| "secret \"door\" was withdrawn".to_owned())
    }

    fn moved_out_of(&self, _: &str, _: (ConfigRecord, &str)) -> bool {
        false
    }
}

/// A Theater `lab` on the bench, which asks for the secret `door` and writes down each code it is given.
struct Lab {
    door: Arc<Door>,
    host: Arc<dyn Environment>,
    dir: tempfile::TempDir,
    nodes: Arc<dyn StationNodes>,
    plugins: Plugins,
}

fn theaters(text: &str) -> Theaters {
    let table: toml::Table = text.parse().unwrap();
    let record = StoredRecord::from_serde(&table).unwrap();
    Theaters::from_records([("lab".to_owned(), record)]).unwrap()
}

fn bench(settings: &str) -> Theaters {
    theaters(&format!(
        "[access.sources]\nexec = [\"desk\"]\nfs = [\"desk\"]\n[access.sources.source.desk]\nprovider = \"bench\"\n{settings}"
    ))
}

fn loaded(limits: &StationLimits) -> Plugins {
    let library = crate::test_binaries::built_library("ai6_test_bohio_bench").expect("the bench");
    PluginPolicy::new(None)
        .station_limits(limits)
        .scan(&[library])
}

impl Lab {
    fn new(door: Door, settings: &str, limits: &StationLimits) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let nodes: Arc<dyn StationNodes> = Arc::new(
            RegistryNodes::new(
                Arc::new(FileRegistry::open(dir.path().join("registry"))),
                "a",
                dir.path(),
            )
            .with_timeout(Duration::from_secs(10)),
        );
        let plugins = loaded(limits).station_nodes(Arc::clone(&nodes));
        let door = Arc::new(door);
        plugins.read_record_secrets(Arc::clone(&door) as Arc<_>);
        let log = dir.path().join("log");
        let written = bench(&format!(
            "token = {{ secret = \"door\" }}\nlog = \"{}\"\n{settings}",
            log.display()
        ));
        let theater = written.find("lab").unwrap();
        let client = plugins.theater_transport("lab", &theater.access).unwrap();
        Self {
            door,
            host: client.environment().unwrap(),
            dir,
            nodes,
            plugins,
        }
    }

    /// Another node for the same Theater, whose settings name no secret.
    fn node(&self) -> Arc<MadeNode> {
        let TheaterAccess::Sources(access) = bench("").find("lab").unwrap().access else {
            panic!("sources");
        };
        self.plugins.made_for("lab", &access).unwrap()
    }

    /// Opens the bench for one command.
    fn enter(&self) -> Result<(), String> {
        self.host
            .start(ExecStart::argv(["true"]))
            .map(drop)
            .map_err(|error| error.message().to_owned())
    }

    /// The codes the bench was given.
    fn given(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

#[test]
fn a_secret_is_read_at_every_opening_and_one_withdrawn_ends_the_next_naming_its_setting() {
    let lab = Lab::new(Door::opened_by(PLANTED), "", &StationLimits::default());
    assert_eq!(
        lab.door.asked.load(Ordering::SeqCst),
        0,
        "nothing was opened"
    );
    lab.enter().unwrap();
    lab.enter().unwrap();
    // The first command is preceded by the `uname` that names the machine's system.
    assert_eq!(lab.given(), [PLANTED; 3]);
    assert!(lab.door.asked.load(Ordering::SeqCst) >= 3, "none is kept");
    lab.door.set(Some("another-code"));
    lab.enter().unwrap();
    assert_eq!(lab.given()[3], "another-code");
    lab.door.set(None);
    let why = lab
        .enter()
        .expect_err("a withdrawn secret opened the bench");
    assert!(why.contains("token") && why.contains("withdrawn"), "{why}");
    assert!(
        !why.contains(PLANTED) && !why.contains("another-code"),
        "{why}"
    );
    assert_eq!(lab.given().len(), 4);
    lab.door.set(Some(PLANTED));
    lab.enter().expect("given again, it opens again");
}

/// Four readings that each wait for the other three end only where no lock is held over one.
#[test]
#[ignore = "a Bohío node reads a source's secret for every control call too, and answers those one after the other"]
fn openings_at_once_read_their_secret_at_once() {
    let mut limits = StationLimits::default();
    limits.transports.sources_secret_wait = crate::bounds::Seconds(Duration::from_secs(20));
    let lab = Lab::new(Door::opened_by(PLANTED), "", &limits);
    // The making of the node reads the secret once by itself, so it is made before the readings wait for each other.
    lab.enter().unwrap();
    let before = lab.given().len();
    let read = lab.door.asked.load(Ordering::SeqCst);
    lab.door.together.store(read + 4, Ordering::SeqCst);
    let began = Instant::now();
    let ended: Vec<_> = std::thread::scope(|scope| {
        let entering: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| (lab.enter(), began.elapsed())))
            .collect();
        entering
            .into_iter()
            .map(|entered| entered.join().unwrap())
            .collect()
    });
    let asked = lab.door.asked.load(Ordering::SeqCst);
    assert!(
        ended.iter().all(|(entered, _)| entered.is_ok()),
        "{ended:?}; asked {asked} times, {read} before"
    );
    assert_eq!(lab.given().len(), before + 4);
}

#[test]
fn a_reading_that_does_not_end_holds_an_opening_no_longer_than_the_setting() {
    let mut limits = StationLimits::default();
    limits.transports.sources_secret_wait = crate::bounds::Seconds(Duration::from_millis(500));
    let lab = Lab::new(Door::opened_by(PLANTED), "", &limits);
    lab.door.stuck.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        let began = Instant::now();
        let why = lab.enter().expect_err("nothing was read");
        assert!(why.contains("not answered in time"), "{why}");
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "{:?}",
            began.elapsed()
        );
    }
    assert_eq!(
        lab.door.asked.load(Ordering::SeqCst),
        1,
        "a provider that still reads is not asked again"
    );
    lab.door.stuck.store(false, Ordering::SeqCst);
    let began = Instant::now();
    while lab.enter().is_err() {
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "it opens once it answers"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_refusal_of_a_source_that_quotes_its_secret_is_told_without_it() {
    let lab = Lab::new(
        Door::opened_by(PLANTED),
        "opens_for = \"somebody-else\"\n",
        &StationLimits::default(),
    );
    let why = lab.enter().expect_err("the bench opens for another");
    assert!(why.contains("does not open for"), "{why}");
    assert!(!why.contains(PLANTED), "{why}");
}

#[test]
fn a_secret_typed_into_a_sources_setting_is_a_finding_by_its_place() {
    let plugins = loaded(&StationLimits::default());
    let found = |settings: &str| {
        RecordFacts::written_in_records(&Roster::default(), &bench(settings), |kind, id| {
            plugins.config_schema_of(kind, id)
        })
    };
    assert_eq!(
        found(&format!("token = \"{PLANTED}\"\n")),
        ["theater.lab.source.desk.token"]
    );
    assert!(found("token = { secret = \"door\" }\n").is_empty());
}

#[test]
fn many_first_calls_make_one_node() {
    let lab = Lab::new(Door::opened_by(PLANTED), "", &StationLimits::default());
    let made = lab.node();
    assert!(!made.runs(), "nothing was asked yet");
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| made.living(false).unwrap());
        }
    });
    assert!(made.runs());
    assert_eq!(made.lock().ended, 1, "one making");
}

#[test]
fn a_node_is_made_at_the_first_use_ends_when_idle_and_what_was_held_is_good_after() {
    let mut limits = StationLimits::default();
    limits.transports.sources_idle = crate::bounds::Seconds(Duration::from_millis(700));
    let lab = Lab::new(Door::opened_by(PLANTED), "", &limits);
    let made = lab.node();
    let host = StationHost::of_sources("lab", Arc::clone(&made), Arc::clone(&lab.nodes)).unwrap();
    let folder = tempfile::tempdir().unwrap();
    assert!(!made.runs(), "nothing was asked yet");
    let held = host.open_dir(&folder.path().display().to_string()).unwrap();
    assert!(made.runs());
    // A program that says nothing for longer than the limit holds its node.
    let quiet = host
        .start(ExecStart::argv(["sh", "-c", "sleep 2; echo done"]))
        .unwrap();
    let mut room = [0; 16];
    let count = quiet.read(STDOUT, &mut room, 10_000).unwrap();
    assert_eq!(&room[..usize::try_from(count).unwrap()], b"done\n");
    quiet.wait(5_000).unwrap();
    drop(quiet);
    let began = Instant::now();
    while made.runs() {
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "the idle node goes on"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::fs::write(folder.path().join("late"), b"late").unwrap();
    assert_eq!(held.stat("late", true).unwrap().size, 4);
    assert!(made.runs(), "what was held made it anew");
}
