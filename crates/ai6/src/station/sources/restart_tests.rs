//! A charge that asks for a Source's polling to restart gets a poll at the desk's next beat,
//! whatever the Source's interval, with a provider built afresh.

use std::sync::atomic::{AtomicUsize, Ordering};

use guatiao::library::ProviderError;

use super::*;
use crate::directorates::registry::sources::SourceBatch;
use crate::directorates::registry::store::FileRegistry;

/// A Source that counts its polls and serves nothing.
struct Counting(Arc<AtomicUsize>);

impl Source for Counting {
    fn poll(&self, _request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(SourceBatch {
            items: Vec::new(),
            cursor: None,
            retry_after_secs: None,
        })
    }
}

#[test]
fn a_restart_polls_a_source_before_its_interval_and_is_spent_by_the_poll() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("operations.toml"),
        "[operation.G]\nintake = \"direct\"\nsources = { a = { ids = [], interval_secs = 3600 } }\n",
    )
    .unwrap();
    let roster = Roster::read_dir(dir.path()).unwrap();
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let board = Arc::new(PollBoard::default());
    let desk = SourceDesk::new("station-a", SourceLimits::default()).board(board.clone());
    let polls = Arc::new(AtomicUsize::new(0));
    let run = || {
        let build = |_: &str, _: &SourceSettings| -> Result<Box<dyn Source>, String> {
            Ok(Box::new(Counting(polls.clone())))
        };
        let build_tracker = |_: &str, _: &SourceSettings| -> Result<Box<dyn Tracker>, String> {
            Err("no tracker".to_owned())
        };
        desk.run_with(&roster, &registry, &build, &build_tracker);
        polls.load(Ordering::SeqCst)
    };

    assert_eq!(run(), 1, "the first beat polls");
    assert_eq!(run(), 1, "the next beat is an hour away");
    assert!(
        !board.ask_restart("G/nothing"),
        "a Source it does not follow"
    );
    assert!(board.ask_restart("G/a"));
    assert_eq!(run(), 2, "a restart polls at the next beat");
    assert_eq!(run(), 2, "and is spent: the interval holds again");
}
