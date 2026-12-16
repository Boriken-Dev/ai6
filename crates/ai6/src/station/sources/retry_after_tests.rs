//! A tracker that asks for a wait (a rate limit's `Retry-After`) is left alone for it, within
//! `retry_after_max`, and the poll board says so.

use std::sync::atomic::{AtomicU64, Ordering};

use guatiao::library::ProviderError;

use super::*;
use crate::bounds::Seconds;
use crate::directorates::registry::sources::SourceBatch;
use crate::directorates::registry::store::FileRegistry;

/// Answers every poll with a rate limit that asks for `AtomicU64` seconds.
struct Limited(Arc<AtomicU64>);

impl Source for Limited {
    fn poll(&self, _request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        Ok(SourceBatch::rate_limited(self.0.load(Ordering::SeqCst)))
    }
}

fn pass(limits: SourceLimits, asked: u64) -> (SourceDesk, Arc<PollBoard>, FileRegistry) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("operations.toml"),
        "[operation.G]\nintake = \"direct\"\nsources = { a = { ids = [] } }\n",
    )
    .unwrap();
    let roster = Roster::read_dir(dir.path()).unwrap();
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let board = Arc::new(PollBoard::default());
    let desk = SourceDesk::new("station-a", limits).board(board.clone());
    let wait = Arc::new(AtomicU64::new(asked));
    let build = |_: &str, _: &SourceSettings| -> Result<Box<dyn Source>, String> {
        Ok(Box::new(Limited(wait.clone())))
    };
    let build_tracker = |_: &str, _: &SourceSettings| -> Result<Box<dyn Tracker>, String> {
        Err("no tracker".to_owned())
    };
    desk.run_with(&roster, &registry, &build, &build_tracker);
    (desk, board, registry)
}

fn next_poll_in(desk: &SourceDesk) -> Duration {
    let due = desk.due.lock().unwrap();
    due[&("G".to_owned(), "a".to_owned())].saturating_duration_since(Instant::now())
}

fn deferred_in(board: &PollBoard) -> Option<f64> {
    board.snapshot()[0]
        .1
        .deferred_until
        .map(|until| until - unix_seconds() as f64)
}

#[test]
fn a_tracker_that_asks_for_a_wait_is_not_polled_before_it() {
    let (desk, board, registry) = pass(SourceLimits::default(), 1_800);

    let health = board.snapshot()[0].1.clone();
    let failure = health.failed.expect("a rate limit fails the poll");
    assert_eq!(failure.step, PollStep::Fetch);
    assert!(failure.error.contains("1800"), "{failure}");
    assert!(
        next_poll_in(&desk) > Duration::from_secs(1_700),
        "{:?}",
        next_poll_in(&desk)
    );
    let deferred = deferred_in(&board).expect("the board shows the deferral");
    assert!((1_790.0..=1_800.0).contains(&deferred), "{deferred}");
    assert!(registry.list_new().unwrap().is_empty());
}

#[test]
fn a_wait_longer_than_the_bound_is_cut_to_it() {
    let limits = SourceLimits {
        retry_after_max: Seconds::new(600),
        ..SourceLimits::default()
    };
    let (desk, board, _registry) = pass(limits, 100_000);

    assert!(next_poll_in(&desk) <= Duration::from_secs(600));
    assert!(next_poll_in(&desk) > Duration::from_secs(590));
    assert!(deferred_in(&board).unwrap() <= 600.0);
    let (desk, _, _) = pass(SourceLimits::default(), 100_000);
    assert!(
        next_poll_in(&desk) <= Duration::from_secs(3_600),
        "an hour is the default bound"
    );
}

#[test]
fn a_wait_shorter_than_the_interval_changes_nothing() {
    let (desk, board, _registry) = pass(SourceLimits::default(), 5);

    assert!(
        next_poll_in(&desk) > Duration::from_secs(50),
        "the 60 second interval stands"
    );
    assert_eq!(deferred_in(&board), None);
    assert!(
        board.snapshot()[0].1.failed.is_some(),
        "it is still reported"
    );
}

#[test]
fn a_zero_bound_ignores_what_the_tracker_asks() {
    let limits = SourceLimits {
        retry_after_max: Seconds::new(0),
        ..SourceLimits::default()
    };
    let (desk, board, _registry) = pass(limits.clone(), 1_800);

    assert!(next_poll_in(&desk) <= Duration::from_secs(60));
    assert_eq!(deferred_in(&board), None);
    let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
    assert!(
        policy
            .judge_section(
                "station",
                &crate::directorates::m::config::StationRuntime::default(),
            )
            .unwrap()
            .is_empty()
    );
    let runtime = crate::directorates::m::config::StationRuntime {
        sources: limits,
        ..Default::default()
    };
    let findings = policy.judge_section("station", &runtime).unwrap();
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].key, "sources.retry_after_max");
}

#[test]
fn the_next_poll_clears_the_deferral() {
    let (_desk, board, _registry) = pass(SourceLimits::default(), 1_800);
    assert!(board.snapshot()[0].1.deferred_until.is_some());

    board.begin("G/a", Duration::from_secs(60), unix_seconds() as f64);

    assert_eq!(board.snapshot()[0].1.deferred_until, None);
}
