//! A poll that never returns costs its own Source and nothing more: it is given up after
//! `poll_deadline`, the desk goes on, and what it returns later is dropped.

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Mutex, atomic::AtomicUsize};

use guatiao::library::ProviderError;

use super::*;
use crate::bounds::TimeLimit;
use crate::directorates::registry::sources::{SourceBatch, SourceItem};
use crate::directorates::registry::store::FileRegistry;

fn item(id: &str) -> SourceItem {
    SourceItem {
        id: id.to_owned(),
        title: format!("Item {id}"),
        body: "Look.".to_owned(),
        url: None,
        labels: Vec::new(),
        author: None,
        updated: "2026-01-01T00:00:00Z".to_owned(),
        code: None,
        code_tag: None,
        event: None,
    }
}

/// The first poll waits for `release` (five seconds at most) and then serves `late-1` and a
/// cursor; every other poll serves `quick-1` at once.
struct Wedge {
    calls: AtomicUsize,
    release: Mutex<Receiver<()>>,
}

impl Source for Wedge {
    fn poll(&self, _request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            let _ = self
                .release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5));
            return Ok(SourceBatch {
                items: vec![item("late-1")],
                cursor: Some("late".to_owned()),
                retry_after_secs: None,
            });
        }
        Ok(SourceBatch {
            items: vec![item("quick-1")],
            cursor: None,
            retry_after_secs: None,
        })
    }
}

struct Shared(Arc<Wedge>);

impl Source for Shared {
    fn poll(&self, request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        self.0.poll(request)
    }
}

fn limits(deadline: TimeLimit) -> SourceLimits {
    SourceLimits {
        poll_deadline: deadline,
        ..SourceLimits::default()
    }
}

fn roster(dir: &std::path::Path) -> Roster {
    std::fs::write(
        dir.join("operations.toml"),
        "[operation.G]\nintake = \"direct\"\nsources = { a = { ids = [] }, b = { ids = [] } }\n",
    )
    .unwrap();
    Roster::read_dir(dir).unwrap()
}

fn desk_with(deadline: TimeLimit) -> (SourceDesk, Arc<PollBoard>) {
    let board = Arc::new(PollBoard::default());
    let desk = SourceDesk::new("station-a", limits(deadline)).board(board.clone());
    (desk, board)
}

fn run(
    desk: &SourceDesk,
    roster: &Roster,
    registry: &FileRegistry,
    wedge: &Arc<Wedge>,
) -> Duration {
    let build = |_: &str, _: &SourceSettings| -> Result<Box<dyn Source>, String> {
        Ok(Box::new(Shared(wedge.clone())))
    };
    let build_tracker = |_: &str, _: &SourceSettings| -> Result<Box<dyn Tracker>, String> {
        Err("no tracker".to_owned())
    };
    let began = Instant::now();
    desk.run_with(roster, registry, &build, &build_tracker);
    began.elapsed()
}

fn wedge() -> (Arc<Wedge>, Sender<()>) {
    let (release, held) = std::sync::mpsc::channel();
    (
        Arc::new(Wedge {
            calls: AtomicUsize::new(0),
            release: Mutex::new(held),
        }),
        release,
    )
}

fn queued(registry: &FileRegistry) -> Vec<String> {
    registry
        .list_new()
        .unwrap()
        .into_iter()
        .map(|brief| brief.key())
        .collect()
}

#[test]
fn a_poll_past_its_deadline_is_abandoned_and_the_other_sources_still_poll() {
    let dir = tempfile::tempdir().unwrap();
    let roster = roster(dir.path());
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let (desk, board) = desk_with(TimeLimit::at(Duration::from_millis(200)));
    let (wedge, _release) = wedge();

    let took = run(&desk, &roster, &registry, &wedge);

    assert!(took < Duration::from_secs(3), "the pass took {took:?}");
    let polls: BTreeMap<_, _> = board.snapshot().into_iter().collect();
    let stuck = &polls["G/a"];
    let failure = stuck.failed.as_ref().expect("the wedged poll failed");
    assert_eq!(failure.step, PollStep::Fetch);
    assert!(failure.error.contains("no answer"), "{failure}");
    assert!(stuck.started.is_none() && stuck.abandoned.is_some());
    assert!(polls["G/b"].failed.is_none(), "{:?}", polls["G/b"]);
    assert_eq!(
        queued(&registry).len(),
        1,
        "the other Source's item was taken"
    );
    let frozen = board.frozen(unix_seconds() as f64, Duration::from_secs(3_600));
    assert_eq!(frozen.len(), 1, "{frozen:?}");
    assert_eq!(frozen[0].source, "G/a");
}

#[test]
fn what_an_abandoned_poll_returns_later_is_never_written() {
    let dir = tempfile::tempdir().unwrap();
    let roster = roster(dir.path());
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let (desk, _board) = desk_with(TimeLimit::at(Duration::from_millis(200)));
    let (wedge, release) = wedge();
    run(&desk, &roster, &registry, &wedge);
    let before = queued(&registry);

    release.send(()).unwrap();
    let returned = desk.abandoned.lock().unwrap()[&("G".to_owned(), "a".to_owned())].clone();
    let waited = Instant::now();
    while !returned.load(std::sync::atomic::Ordering::Acquire) {
        assert!(
            waited.elapsed() < Duration::from_secs(5),
            "it never returned"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(100));

    assert_eq!(queued(&registry), before, "the late item was not queued");
    assert_eq!(registry.source_cursor("G", "a").unwrap(), None);
}

#[test]
fn a_source_whose_abandoned_fetch_still_runs_is_not_polled_again() {
    let dir = tempfile::tempdir().unwrap();
    let roster = roster(dir.path());
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let (desk, board) = desk_with(TimeLimit::at(Duration::from_millis(200)));
    let (wedge, _release) = wedge();
    run(&desk, &roster, &registry, &wedge);
    let since = board.snapshot()[0].1.abandoned;
    desk.due.lock().unwrap().clear();

    run(&desk, &roster, &registry, &wedge);

    let polls: BTreeMap<_, _> = board.snapshot().into_iter().collect();
    assert_eq!(polls["G/a"].abandoned, since, "the charge is told once");
    assert!(
        polls["G/a"]
            .failed
            .as_ref()
            .is_some_and(|failure| failure.error.contains("still running")),
        "{:?}",
        polls["G/a"]
    );
    // One fetch for `a` and one for `b` the first time, one more for `b` now.
    assert_eq!(wedge.calls.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[test]
fn no_deadline_waits_for_the_poll() {
    let dir = tempfile::tempdir().unwrap();
    let roster = roster(dir.path());
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let (desk, board) = desk_with(TimeLimit::UNBOUNDED);
    let (wedge, release) = wedge();
    release.send(()).unwrap();

    run(&desk, &roster, &registry, &wedge);

    let polls: BTreeMap<_, _> = board.snapshot().into_iter().collect();
    assert!(polls["G/a"].failed.is_none() && polls["G/a"].abandoned.is_none());
    assert_eq!(queued(&registry).len(), 2);
}

#[test]
fn an_unbounded_deadline_is_reported_and_the_default_is_not() {
    let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
    let mut runtime = crate::directorates::m::config::StationRuntime::default();
    assert!(
        policy
            .judge_section("station", &runtime)
            .unwrap()
            .is_empty()
    );
    runtime.sources = limits(TimeLimit::UNBOUNDED);
    let findings = policy.judge_section("station", &runtime).unwrap();
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].key, "sources.poll_deadline");
}

/// A Source that echoes a whole response when it fails.
struct Echo;

impl Source for Echo {
    fn poll(&self, _request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        Err(ProviderError::new(
            guatiao::Status::GUATIAO_ERR_INTERNAL,
            &"a long page ".repeat(100),
        ))
    }
}

#[test]
fn how_a_poll_failed_is_kept_to_the_setting_and_marked() {
    let dir = tempfile::tempdir().unwrap();
    let roster = roster(dir.path());
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let board = Arc::new(PollBoard::default());
    let desk = SourceDesk::new(
        "station-a",
        SourceLimits {
            error_bytes: crate::Limit::at(40),
            ..limits(TimeLimit::UNBOUNDED)
        },
    )
    .board(board.clone());
    let build =
        |_: &str, _: &SourceSettings| -> Result<Box<dyn Source>, String> { Ok(Box::new(Echo)) };
    let build_tracker = |_: &str, _: &SourceSettings| -> Result<Box<dyn Tracker>, String> {
        Err("no tracker".to_owned())
    };
    desk.run_with(&roster, &registry, &build, &build_tracker);
    let polls: BTreeMap<_, _> = board.snapshot().into_iter().collect();
    let error = &polls["G/a"].failed.as_ref().expect("it failed").error;
    assert!(error.len() <= 40 && error.ends_with('…'), "{error}");
}
