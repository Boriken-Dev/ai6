//! The Station charge restarts a failing Source's polling and is told what the poll came to.

use super::tests::{desk, live_station};
use crate::station::sources::PollBoard;
use crate::wire::{PollFailure, PollStep};

/// What a desk does at its beat: takes the restart asked of `source` and polls, failing with `error`.
fn poll_when_asked(board: std::sync::Arc<PollBoard>, source: &'static str, error: &'static str) {
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < deadline {
            if board.take_restart(source) {
                let now = super::super::unix_now();
                board.begin(source, std::time::Duration::from_secs(600), now);
                board.end(source, now, Some(PollFailure::at(PollStep::Fetch, error)));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    });
}

#[tokio::test]
async fn a_restart_polls_the_source_at_once_and_says_what_the_poll_failed_with() {
    let root = tempfile::tempdir().unwrap();
    let state = live_station(root.path()).await;
    let board = state.charges.polls.clone();
    board.expect(
        "G/tracker",
        std::time::Duration::from_secs(600),
        super::super::unix_now(),
    );
    poll_when_asked(board, "G/tracker", "the tracker answered 503");
    let desk = desk(&state);
    let answered = tokio::task::spawn_blocking(move || desk.restart_source("G/tracker"))
        .await
        .unwrap()
        .unwrap();
    let said = serde_json::to_value(&answered).unwrap();
    assert_eq!(said["polled"], true, "{said}");
    assert!(
        said["failed"]
            .as_str()
            .unwrap()
            .contains("the tracker answered 503"),
        "{said}"
    );
    let audited: Vec<_> = state
        .intake
        .list_audit_by_action("station.source.restart", 10)
        .unwrap();
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].actor, "charge:station:test");
    assert_eq!(audited[0].target, "G/tracker");
    crate::station::server::charges::close_all(&state).await;
}

#[tokio::test]
async fn a_source_the_station_does_not_poll_is_refused_and_nothing_is_audited() {
    let root = tempfile::tempdir().unwrap();
    let state = live_station(root.path()).await;
    state.charges.polls.expect(
        "G/tracker",
        std::time::Duration::from_secs(600),
        super::super::unix_now(),
    );
    let desk = desk(&state);
    let refused = tokio::task::spawn_blocking(move || desk.restart_source("H/elsewhere"))
        .await
        .unwrap()
        .unwrap_err();
    assert!(
        refused.contains("does not poll") && refused.contains("G/tracker"),
        "{refused}"
    );
    assert!(
        state
            .intake
            .list_audit_by_action("station.source.restart", 10)
            .unwrap()
            .is_empty()
    );
    crate::station::server::charges::close_all(&state).await;
}
