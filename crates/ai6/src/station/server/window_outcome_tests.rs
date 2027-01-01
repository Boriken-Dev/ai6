//! A standing Mission whose claimed window has no Run yet: its latest Run is the last window's, and
//! nothing it said or came to is filed, settled or named for the new one.

use std::path::Path;
use std::time::Duration;

use super::placement_tests::pinned_brief;
use super::tests::test_state;
use super::*;
use crate::directorates::m::mission::MissionState;
use crate::directorates::registry::brief_data::{LeaseMeta, SleeperOrigin};
use crate::directorates::registry::runs::{NewRun, RunRecord, RunResult, RunStatus, RunUpdate};
use crate::directorates::registry::store::{Brief, FiledBrief, LeaseRecovery, Reentry, window_run};

const LAST: &str = "20261201T0300Z";
const NOW: &str = "20261202T0300Z";
const AGENTS: &str = "[role.writer]\npurpose = \"Writes\"\npolicy = \"Write it.\"\n\
     [agent.007]\nhandler = \"mock-verdict\"\nmodel = \"clear\"\nroles = [\"writer\"]\n";

fn book(root: &Path, operation: &str) -> DaemonState {
    let mut state = test_state(root, operation, AGENTS);
    state.missions = Arc::new(Mutex::new(MissionStore::default()));
    publish_station_check_in(&state);
    state
}

#[cfg(feature = "sqlite")]
fn on_sqlite(
    root: &Path,
    operation: &str,
) -> (
    DaemonState,
    crate::directorates::registry::suite::SqliteStore,
) {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let mut state = book(root, operation);
    state.intake = Arc::new(crate::SqlRegistry::open(&store.location()).unwrap());
    publish_station_check_in(&state);
    (state, store)
}

fn for_window(brief: &Brief, window: &str) -> Brief {
    let mut next = brief.clone();
    next.data.sleeper = Some(SleeperOrigin {
        operation: "G".to_owned(),
        name: "daily".to_owned(),
        window: window.to_owned(),
        manual: None,
        event: None,
        standing: true,
        resume: false,
        definition: None,
        sweep: None,
    });
    next
}

/// Claims the brief `key` for the Station `away`, whose claim runs out at once.
fn claim_away(state: &DaemonState, key: &str) -> Lease {
    let meta = LeaseMeta {
        mission_id: Some(key.to_owned()),
        operation: Some("G".to_owned()),
        ..LeaseMeta::default()
    };
    let lease = state
        .intake
        .claim_with_lease(Some(key), "away", Duration::from_millis(1), meta)
        .unwrap()
        .expect("the brief is claimed");
    std::thread::sleep(Duration::from_millis(20));
    lease
}

/// The Run `number` of `key` on `away` for `window`, which ended with `result` or was lost.
fn run_away(
    state: &DaemonState,
    key: &str,
    (number, window): (u32, &str),
    result: Option<MissionState>,
) -> RunRecord {
    let id = format!("{key}-{number}");
    let opened = state
        .intake
        .open_run(
            NewRun::builder(id.as_str(), key, "away")
                .operation("G")
                .number(number, None)
                .window(window)
                .provider_id(format!("provider-{number}"))
                .build(),
            Duration::from_millis(1),
        )
        .unwrap();
    let Some(result) = result else {
        std::thread::sleep(Duration::from_millis(20));
        return state.intake.lose_run(&id, "its Station went dark").unwrap();
    };
    let update = RunUpdate::default()
        .result(RunResult::new(result))
        .status(RunStatus::Ended);
    state
        .intake
        .update_run(&id, "away", opened.fence, update)
        .unwrap()
}

/// A standing Mission claimed by `away` for the window [`NOW`], which has no Run; the Run of the
/// window [`LAST`] ended with `result` or was lost.
fn claimed_without_a_run(
    state: &DaemonState,
    name: &str,
    result: Option<MissionState>,
) -> (String, Lease) {
    let brief = for_window(&pinned_brief(&format!("window-{name}"), &[]), NOW);
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    run_away(state, &key, (1, LAST), result);
    let lease = claim_away(state, &key);
    (key, lease)
}

fn filed(state: &DaemonState, key: &str) -> FiledBrief {
    state.intake.filed_brief(key).unwrap().unwrap()
}

fn result_of(state: &DaemonState, key: &str, number: u32) -> (String, Option<String>) {
    let run = state.intake.run(&format!("{key}-{number}")).unwrap();
    let result = run.unwrap().result.unwrap();
    (result.state.to_string(), result.reason)
}

fn stop(state: &DaemonState) {
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

/// `on_lost = "fail"` fails lost work. A window with no Run lost none, whatever became of the last
/// one's, and a last one that waits for its verdict does not hold the new window up.
fn a_window_with_no_run_lost_none(state: &DaemonState) {
    for (name, last) in [
        ("lost", None),
        ("judged", Some(MissionState::Verifying)),
        ("held", Some(MissionState::Held)),
    ] {
        let (_, lease) = claimed_without_a_run(state, name, last);
        let found = recovery::extract(state, &lease);
        assert!(matches!(found, recovery::Extraction::Requeue), "{name}");
    }
    // The last window's Run that nobody ended is lost, and the new window is queued all the same.
    let brief = for_window(&pinned_brief("window-open", &[]), NOW);
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    let left = NewRun::builder("left-open", key.as_str(), "away")
        .operation("G")
        .window(LAST)
        .build();
    state
        .intake
        .open_run(left, Duration::from_millis(1))
        .unwrap();
    let lease = claim_away(state, &key);
    assert!(matches!(
        recovery::extract(state, &lease),
        recovery::Extraction::Requeue
    ));
    let left = state.intake.run("left-open").unwrap().unwrap();
    assert_eq!(left.status, RunStatus::Lost);

    // A Run of the claimed window that was lost still is.
    let (key, lease) = claimed_without_a_run(state, "own", Some(MissionState::Done));
    run_away(state, &key, (2, NOW), None);
    assert_eq!(recovery::extract(state, &lease).max_runs(3), Some(0));
    stop(state);
}

#[test]
fn a_window_with_no_run_lost_none_on_the_file_registry() {
    let root = tempfile::tempdir().unwrap();
    a_window_with_no_run_lost_none(&book(root.path(), "on_lost = \"fail\"\n"));
}

#[cfg(feature = "sqlite")]
#[test]
fn a_window_with_no_run_lost_none_on_sqlite() {
    let root = tempfile::tempdir().unwrap();
    let (state, _store) = on_sqlite(root.path(), "on_lost = \"fail\"\n");
    a_window_with_no_run_lost_none(&state);
}

#[test]
fn the_reason_a_window_failed_is_not_written_on_the_last_windows_run() {
    let root = tempfile::tempdir().unwrap();
    let state = book(root.path(), "");
    let (key, lease) = claimed_without_a_run(&state, "reason", None);
    assert_eq!(
        state.intake.recover(&lease, 0, "hq").unwrap(),
        Some(LeaseRecovery::Failed)
    );
    standing::recovered_failed(&state, &key);
    assert_eq!(
        result_of(&state, &key, 1),
        ("abandoned".to_owned(), Some("superseded".to_owned()))
    );

    // A window that had a Run says on it why it failed.
    let (key, lease) = claimed_without_a_run(&state, "own-reason", Some(MissionState::Done));
    run_away(&state, &key, (2, NOW), None);
    state.intake.recover(&lease, 0, "hq").unwrap();
    standing::recovered_failed(&state, &key);
    assert_eq!(result_of(&state, &key, 2).0, "failed");
    assert_eq!(result_of(&state, &key, 1).0, "done");
    stop(&state);
}

/// A Mission that ended failed here, its brief entered again for the window [`NOW`].
async fn ended_here_and_entered_again(state: &DaemonState, name: &str) -> String {
    let mut brief = pinned_brief(&format!("window-{name}-{}", std::process::id()), &[]);
    brief.role = Some("writer".to_owned());
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(state);
    schedule_queued_once(state).await;
    let key = brief.key();
    super::tests::wait_for_verifying(state, &key).await;
    let verdict = crate::directorates::registry::runs::MissionVerdict::new(
        crate::directorates::registry::runs::OutcomeVerdict::FailedVerification,
        "person-m",
        state.clock.now() as f64,
        None,
    );
    state.intake.record_verdict("G", &key, &verdict).unwrap();
    verdicts::settle_held(state);
    super::tests::wait_for_state(state, &key, MissionState::Failed).await;
    let queued = state
        .intake
        .requeue_failed(&key, &|filed| for_window(filed, NOW))
        .unwrap();
    assert!(matches!(queued, Reentry::Queued(_)), "{queued:?}");
    key
}

#[tokio::test]
async fn a_window_filed_lost_elsewhere_is_not_refiled_with_the_last_ones_outcome() {
    let root = tempfile::tempdir().unwrap();
    let state = book(root.path(), "");
    for (name, ran) in [("no-run", false), ("other-run", true)] {
        let key = ended_here_and_entered_again(&state, name).await;
        if ran {
            run_away(&state, &key, (2, NOW), None);
        }
        let lease = claim_away(&state, &key);
        assert_eq!(
            state.intake.recover(&lease, 0, "hq").unwrap(),
            Some(LeaseRecovery::Failed)
        );
        assert!(!file_settled_brief(&state, &key).unwrap(), "{name}");
        let filed = filed(&state, &key);
        let outcome = filed.outcome.as_ref().map(crate::MissionOutcome::state);
        assert_eq!(outcome, Some("lost"), "{name}: {filed:?}");
    }
    stop(&state);
}

#[tokio::test]
async fn a_queued_window_another_station_ran_is_not_filed_with_what_ended_here() {
    let root = tempfile::tempdir().unwrap();
    let state = book(root.path(), "");
    let key = ended_here_and_entered_again(&state, "queued-again").await;
    run_away(&state, &key, (2, NOW), None);
    assert!(!file_settled_brief(&state, &key).unwrap());
    let filed = filed(&state, &key);
    assert_eq!(filed.state, crate::BriefState::New, "{filed:?}");
    assert!(filed.outcome.is_none(), "{filed:?}");
    stop(&state);
}

#[cfg(feature = "publisher")]
#[test]
fn an_unconfirmed_cancel_names_no_run_for_a_window_that_had_none() {
    let root = tempfile::tempdir().unwrap();
    let state = book(root.path(), "");
    let (none, _) = claimed_without_a_run(&state, "cancel-none", Some(MissionState::Done));
    let (own, _) = claimed_without_a_run(&state, "cancel-own", Some(MissionState::Done));
    run_away(&state, &own, (2, NOW), None);
    for key in [&none, &own] {
        assert!(state.intake.request_cancel(key, 1.0).unwrap());
    }
    controls::settle_unconfirmed_cancels(&state);
    let named = |key: &str| {
        let filed = filed(&state, key);
        assert_eq!(filed.state, crate::BriefState::Failed, "{filed:?}");
        let outcome = filed.outcome.unwrap();
        outcome.as_ended().unwrap().run_id.clone().flatten()
    };
    assert_eq!(named(&none), None);
    assert_eq!(named(&own).as_deref(), Some("provider-2"));
    stop(&state);
}

/// A Mission resumed when its Run's record is gone opens one that answers the window it is claimed for.
#[test]
fn a_run_opened_by_a_resume_answers_the_claimed_window() {
    let root = tempfile::tempdir().unwrap();
    let state = test_state(root.path(), "", AGENTS);
    let mission = state
        .missions
        .lock()
        .unwrap()
        .get("mission-1")
        .cloned()
        .unwrap();
    let manifest = LaunchManifest {
        pool: None,
        handler_provider: "mock-verdict".to_owned(),
        terminal_provider: "mock-terminal".to_owned(),
        working_directory: root.path().to_string_lossy().into_owned(),
        model: None,
        effort: None,
        cover: None,
        station_id: Some(state.station_id.clone()),
        theater_id: None,
        mode: Default::default(),
        run: None,
        runner: None,
        clearance: None,
        overlays: Vec::new(),
        history: None,
    };
    state
        .missions
        .lock()
        .unwrap()
        .set_operation("mission-1", manifest)
        .unwrap();
    let brief = for_window(&pinned_brief("window-resumed", &[]), NOW);
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    let meta = LeaseMeta {
        mission_id: Some("mission-1".to_owned()),
        operation: Some("G".to_owned()),
        ..LeaseMeta::default()
    };
    state
        .intake
        .claim_with_lease(
            Some(key.as_str()),
            &state.station_id,
            Duration::from_secs(60),
            meta,
        )
        .unwrap()
        .expect("the brief is claimed");
    let hold = acquire_run_hold(
        &state,
        &mission,
        &RunId::try_from("provider-1".to_owned()).unwrap(),
    )
    .unwrap();
    let run = state.intake.run(&hold.id).unwrap().unwrap();
    assert_eq!(run.window.as_deref(), Some(NOW));
    let answered = window_run(state.intake.as_ref(), &key, "mission-1").unwrap();
    assert_eq!(answered.map(|run| run.id), Some(hold.id));
    stop(&state);
}
