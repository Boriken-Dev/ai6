//! A Station on a slow link keeps its Missions: leases last as long as the Station sets, a
//! Mission waiting for a person is never lost for want of a renewal, and a verdict settles a
//! Mission whose brief the Registry had already let go of.

use crate::directorates::m::mission::MissionState;
use crate::directorates::registry::runs::ResultState;
use std::path::Path;
use std::time::Duration;

use super::placement_tests::{empty_book, pinned_brief};
use super::tests::{wait_for_state, wait_for_verifying};
use super::*;
use crate::bounds::Seconds;
use crate::bounds::TimeLimit;
use crate::directorates::registry::brief_data::LeaseMeta;
use crate::directorates::registry::limits::RegistryLimits;
use crate::directorates::registry::runs::{
    BriefGeneration, NewRun, RunResult, RunStatus, RunUpdate,
};
use crate::directorates::registry::runs::{MissionVerdict, OutcomeVerdict};
use crate::directorates::registry::store::FileRegistry;
use crate::directorates::registry::store::LeaseRecovery;
use crate::station::limits::StationLimits;

const AGENTS: &str = "[role.writer]\npurpose = \"Writes\"\npolicy = \"Write it.\"\n\
     [agent.007]\nhandler = \"mock-verdict\"\nmodel = \"clear\"\nroles = [\"writer\"]\n";

/// A Mission that ended its work and waits for a person's verdict, its brief claimed here.
async fn verifying(root: &Path, name: &str) -> (DaemonState, String) {
    let state = empty_book(root, AGENTS);
    let mut brief = pinned_brief(&format!("lease-{name}-{}", std::process::id()), &[]);
    brief.role = Some("writer".to_owned());
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    schedule_queued_once(&state).await;
    let mission_id = brief.key();
    wait_for_verifying(&state, &mission_id).await;
    (state, mission_id)
}

/// The brief's lease runs out while its Station is away.
fn lapse_brief_lease(state: &DaemonState, mission_id: &str) -> Lease {
    let gone = Duration::from_nanos(1);
    state
        .intake
        .renew(mission_id, &state.station_id, gone)
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    state
        .intake
        .expired()
        .unwrap()
        .into_iter()
        .find(|lease| lease.key() == mission_id)
        .expect("the brief's lease ran out")
}

fn confirm(state: &DaemonState, mission_id: &str) {
    let verdict = MissionVerdict::new(
        OutcomeVerdict::Confirmed,
        "person-m",
        state.clock.now() as f64,
        None,
    );
    state
        .intake
        .record_verdict("G", mission_id, &verdict)
        .unwrap();
}

#[tokio::test]
async fn a_renewal_later_than_a_minute_after_the_last_still_finds_the_lease_held() {
    let root = tempfile::tempdir().unwrap();
    let (state, mission_id) = verifying(root.path(), "renewal").await;
    renew_run_leases(&state);
    let record = state.intake.latest_run(&mission_id).unwrap().unwrap();
    // The 60 seconds every lease once lasted had passed by the time a Station on a distant
    // Registry came round again.
    let a_slow_round = unix_now() + 90.0;
    assert!(record.leased_at(a_slow_round), "{record:?}");
    assert!(record.lease_expires - unix_now() > 170.0);
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn the_lease_lasts_as_long_as_the_station_sets() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, mission_id) = verifying(root.path(), "setting").await;
    let mut limits = StationLimits::default();
    limits.scheduler.lease = Seconds::new(7);
    state.station = state.station.clone().into_builder().limits(limits).build();
    assert_eq!(state.mission_lease(), Duration::from_secs(7));
    renew_run_leases(&state);
    let record = state.intake.latest_run(&mission_id).unwrap().unwrap();
    let left = record.lease_expires - unix_now();
    assert!((5.0..=7.5).contains(&left), "{left}");
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn a_verifying_mission_whose_leases_ran_out_waits_for_its_verdict() {
    let root = tempfile::tempdir().unwrap();
    let (state, mission_id) = verifying(root.path(), "waits").await;
    // Its Run lease lapses as well.
    let hold = run_hold(&state, &mission_id).unwrap();
    state
        .intake
        .renew_run(
            &hold.id,
            &state.station_id,
            hold.fence,
            Duration::from_nanos(1),
        )
        .unwrap();
    let lapsed = lapse_brief_lease(&state, &mission_id);

    let extraction = recovery::extract(&state, &lapsed);
    assert!(matches!(extraction, recovery::Extraction::Wait));
    assert_eq!(extraction.max_runs(3), None);
    let record = state.intake.latest_run(&mission_id).unwrap().unwrap();
    assert!(!record.status.is_closed(), "its Run is not given up");
    assert_eq!(
        state
            .intake
            .filed_brief(&mission_id)
            .unwrap()
            .unwrap()
            .state,
        crate::BriefState::Claimed
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn a_verdict_of_done_settles_a_mission_filed_lost_while_its_station_was_away() {
    let root = tempfile::tempdir().unwrap();
    let (state, mission_id) = verifying(root.path(), "lost").await;
    let lapsed = lapse_brief_lease(&state, &mission_id);
    // Recovery as it was before a verifying Mission waited: the last run spent.
    assert_eq!(
        state.intake.recover(&lapsed, 0, "hq").unwrap(),
        Some(LeaseRecovery::Failed)
    );
    let filed = state.intake.filed_brief(&mission_id).unwrap().unwrap();
    assert_eq!(
        (
            filed.state.as_str(),
            filed.outcome.as_ref().map(crate::MissionOutcome::state)
        ),
        ("failed", Some("lost"))
    );

    confirm(&state, &mission_id);
    verdicts::settle_held(&state);
    wait_for_state(&state, &mission_id, MissionState::Done).await;

    let filed = state.intake.filed_brief(&mission_id).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Done);
    let outcome = filed.outcome.unwrap();
    assert_eq!(outcome.state(), "done", "{outcome}");
    let verdict = outcome.as_ended().and_then(|ended| ended.verdict.as_ref());
    assert_eq!(
        verdict.map(|verdict| verdict.verdict),
        Some(crate::directorates::registry::runs::OutcomeVerdict::Confirmed),
        "{outcome}"
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn a_verdict_of_done_settles_a_mission_whose_brief_was_queued_again() {
    let root = tempfile::tempdir().unwrap();
    let (state, mission_id) = verifying(root.path(), "requeued").await;
    let lapsed = lapse_brief_lease(&state, &mission_id);
    assert_eq!(
        state.intake.recover(&lapsed, 3, "hq").unwrap(),
        Some(LeaseRecovery::Requeued)
    );

    confirm(&state, &mission_id);
    verdicts::settle_held(&state);
    wait_for_state(&state, &mission_id, MissionState::Done).await;

    let filed = state.intake.filed_brief(&mission_id).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Done, "{filed:?}");
    assert!(state.intake.list_new().unwrap().is_empty());
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[test]
fn a_station_whose_check_in_is_over_a_minute_old_is_still_healthy_for_placement() {
    use crate::directorates::m::placement::StationFacts;

    let root = tempfile::tempdir().unwrap();
    let registry = crate::directorates::registry::store::FileRegistry::open(root.path());
    registry.check_in("slow", Default::default()).unwrap();
    let record = registry.stations(Duration::MAX).unwrap().remove(0);
    let window = registry.limits().stations.gone_dark_after.0;
    let late = StationFacts::from_record(&record, record.seen() + 100.0, window, 0);
    assert!(late.healthy, "silent for {}", late.silent_for);
    let gone = StationFacts::from_record(&record, record.seen() + 400.0, window, 0);
    assert!(!gone.healthy);
}

/// A Mission whose harness started and stays quiet, its brief claimed here and its Run live.
async fn started_quiet(state: &DaemonState, id: &str) -> String {
    let mut brief = pinned_brief(id, &[]);
    brief.agent = Some("007".to_owned());
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(state);
    schedule_queued_once(state).await;
    let mission_id = brief.key();
    wait_for_state(state, &mission_id, MissionState::Blocked).await;
    state
        .missions
        .lock()
        .unwrap()
        .transition(&mission_id, MissionState::Working)
        .unwrap();
    mission_id
}

#[tokio::test]
async fn a_run_that_sends_nothing_after_it_starts_is_a_failed_start_and_its_brief_is_queued_again()
{
    let root = tempfile::tempdir().unwrap();
    let mut state = empty_book(root.path(), "[agent.007]\nhandler = \"mock-agent\"\n");
    let silent = started_quiet(&state, "start-silent").await;
    let speaking = started_quiet(&state, "start-speaking").await;
    // Both are launched by a wrapper whose spawn banner reaches the same stream; only what follows the
    // marker is the harness.
    let banner = b"ai6: spawned harness 007\n";
    let marker = crate::directorates::medical::watchdog::HARNESS_MARKER;
    let runs = state.runs.lock().unwrap();
    for id in [&silent, &speaking] {
        runs[id].watchdog.start_after_marker();
        runs[id].watchdog.record_terminal_output(banner);
    }
    runs[&speaking]
        .watchdog
        .record_terminal_output(&[marker, b"Welcome\n"].concat());
    drop(runs);
    std::sync::Arc::make_mut(&mut state.station.limits)
        .scheduler
        .start_deadline = crate::bounds::TimeLimit::at(Duration::from_millis(1));
    std::thread::sleep(Duration::from_millis(20));

    assert_eq!(health::surrender_stuck(&state), vec![silent.clone()]);
    assert!(!state.runs.lock().unwrap().contains_key(&silent));
    assert!(state.runs.lock().unwrap().contains_key(&speaking));
    assert!(
        state
            .intake
            .list_new()
            .unwrap()
            .iter()
            .any(|brief| brief.key() == silent),
        "queued again for placement"
    );
    assert!(
        health::declined_here(&state, unix_now()).is_empty(),
        "a failed start does not leave this Station out of the retry"
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

/// A Mission whose harness ended has no live Run while its safe house is finished; its claim goes
/// on, and it is not named as one with nothing behind it.
#[tokio::test]
async fn a_mission_being_closed_is_not_an_orphan_and_one_that_waits_for_its_check_is_not_either() {
    let root = tempfile::tempdir().unwrap();
    let state = empty_book(root.path(), "[agent.007]\nhandler = \"mock-agent\"\n");
    let id = started_quiet(&state, "closing").await;
    let run = Arc::clone(&state.runs.lock().unwrap()[&id].run);
    let finished = finish_operation(&state, &id, &run, None).expect("the Run is the Mission's");
    assert!(state.runs.lock().unwrap().is_empty(), "no live Run");
    assert!(health::orphaned(&state).is_empty(), "it is being closed");

    state
        .missions
        .lock()
        .unwrap()
        .transition(&id, MissionState::Verifying)
        .unwrap();
    drop(finished);
    assert!(health::orphaned(&state).is_empty(), "it waits for a check");
}

#[tokio::test]
async fn a_claim_with_no_live_run_is_reported_not_renewed_and_given_back_once_it_lapses() {
    let root = tempfile::tempdir().unwrap();
    let state = empty_book(root.path(), "[agent.007]\nhandler = \"mock-agent\"\n");
    let id = started_quiet(&state, "orphan-claim").await;
    let record = |state: &DaemonState| state.intake.latest_run(&id).unwrap().unwrap();
    assert!(health::orphaned(&state).is_empty(), "its Run is live");

    // The harness is gone and nothing is queued for the claim.
    state.runs.lock().unwrap().remove(&id);
    assert_eq!(health::orphaned(&state), BTreeSet::from([id.clone()]));
    let mut facts = crate::wire::CheckIn::default();
    health::check_in_facts(&state, &mut facts);
    assert_eq!(facts.orphaned, BTreeSet::from([id.clone()]));
    assert!(
        health::degradations(&state)
            .iter()
            .any(|found| found.kind == "orphaned-claim" && found.subject == id)
    );

    // Both leases are short enough that a held claim would be renewed this round.
    let station = state.station_id.clone();
    let soon = Duration::from_secs(20);
    state.intake.renew(&id, &station, soon).unwrap();
    let hold = run_hold(&state, &id).unwrap();
    state
        .intake
        .renew_run(&hold.id, &station, hold.fence, soon)
        .unwrap();
    schedule_intake_once(&state);
    renew_run_leases(&state);
    let left = state.intake.lease(&id).unwrap().unwrap().expires() - unix_now();
    assert!(left < 25.0, "the claim was renewed: {left} s left");
    assert!(
        record(&state).lease_expires - unix_now() < 25.0,
        "the Run lease was renewed"
    );

    state
        .intake
        .renew(&id, &station, Duration::from_nanos(1))
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    schedule_intake_once(&state);
    assert!(
        !matches!(
            super::tests::mission_state(&state, &id).state,
            MissionState::Working
        ),
        "the lapsed claim was handed back"
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

/// A brief another Station (`away`) claimed and left, its claim run out, with the Run that
/// Station opened for it reporting `result`, closed when `ended`.
pub(super) fn left_behind(
    state: &DaemonState,
    name: &str,
    result: RunResult,
    ended: bool,
) -> String {
    let brief = pinned_brief(&format!("sweep-{name}-{}", std::process::id()), &[]);
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    state
        .intake
        .claim_with_lease(
            Some(key.as_str()),
            "away",
            Duration::from_nanos(1),
            LeaseMeta::mission(&key),
        )
        .unwrap()
        .expect("the brief is claimed");
    let new = NewRun::builder(format!("run-{key}"), &key, "away")
        .operation("G")
        .number(1, None)
        .build();
    let opened = state
        .intake
        .open_run(new, Duration::from_secs(600))
        .unwrap();
    let mut update = RunUpdate::default().result(result);
    if ended {
        update = update.status(RunStatus::Ended);
    }
    state
        .intake
        .update_run(&opened.id, "away", opened.fence, update)
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    key
}

#[tokio::test]
async fn a_claimed_brief_whose_run_ended_is_settled_by_the_sweep() {
    let root = tempfile::tempdir().unwrap();
    let state = empty_book(root.path(), AGENTS);
    let done = left_behind(&state, "done", RunResult::new(MissionState::Done), true);
    let failed = left_behind(
        &state,
        "failed",
        RunResult::new(MissionState::Failed).reason(Some("the harness broke".to_owned())),
        true,
    );
    let replaced = left_behind(
        &state,
        "replaced",
        RunResult::new(MissionState::Abandoned).reason(Some(RunResult::REDISPATCHED.to_owned())),
        true,
    );
    let ended =
        |key: &str| recovery::ended_mission(&state.intake.latest_run(key).unwrap().unwrap());
    assert_eq!(ended(&done), Some(MissionState::Done));
    assert_eq!(ended(&failed), Some(MissionState::Failed));
    assert_eq!(
        ended(&replaced),
        None,
        "a Run another replaced ended nothing"
    );

    assert!(schedule_intake_once(&state));

    let filed = |key: &str| state.intake.filed_brief(key).unwrap().unwrap();
    let done = filed(&done);
    assert_eq!(
        done.state,
        crate::BriefState::Done,
        "queued again instead: {done:?}"
    );
    assert_eq!(
        done.outcome.as_ref().map(crate::MissionOutcome::state),
        Some("done")
    );
    let failed = filed(&failed);
    assert_eq!(
        failed.state,
        crate::BriefState::Failed,
        "queued again instead: {failed:?}"
    );
    assert_eq!(
        failed
            .outcome
            .as_ref()
            .and_then(crate::MissionOutcome::reason),
        Some("the harness broke")
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn a_verifying_mission_on_a_gone_station_is_reported_after_the_setting() {
    use crate::directorates::registry::reports::ReportFilter;

    let root = tempfile::tempdir().unwrap();
    let mut state = empty_book(root.path(), AGENTS);
    let registry = |after: TimeLimit| -> Arc<FileRegistry> {
        let mut limits = RegistryLimits::default();
        limits.stations.gone_dark_after = Seconds(Duration::from_millis(10));
        limits.stations.verifying_gone_after = after;
        Arc::new(
            FileRegistry::builder(root.path().join("registry"))
                .limits(limits)
                .build(),
        )
    };
    state.intake = registry(TimeLimit::secs(3_600));
    let key = left_behind(
        &state,
        "gone",
        RunResult::new(MissionState::Verifying),
        false,
    );
    state.intake.check_in("away", Default::default()).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let reports = |state: &DaemonState| {
        state
            .intake
            .reports(&ReportFilter::default())
            .unwrap()
            .into_iter()
            .filter(|report| report.kind == "verifying_gone")
            .collect::<Vec<_>>()
    };

    // Dark, but not yet away for as long as the setting says.
    schedule_intake_once(&state);
    assert!(reports(&state).is_empty());

    // The setting has no floor: nothing stops it from being as short as the Station is dark.
    state.intake = registry(TimeLimit::secs(0));
    schedule_intake_once(&state);
    let found = reports(&state);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].title.contains("away"), "{}", found[0].title);
    assert!(
        found[0].text.contains("verifying since"),
        "{}",
        found[0].text
    );
    assert!(found[0].text.contains("\"away\""), "{}", found[0].text);
    schedule_intake_once(&state);
    assert_eq!(
        reports(&state).len(),
        1,
        "one Report for the Mission, not one a round"
    );

    // It is put in front of a person, never failed.
    let filed = state.intake.filed_brief(&key).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Claimed);
    let run = state.intake.latest_run(&key).unwrap().unwrap();
    assert!(!run.status.is_closed());
    assert_eq!(
        run.result.map(|result| result.state),
        Some(ResultState::Known(MissionState::Verifying))
    );

    // And `none` never reports.
    let other = left_behind(
        &state,
        "never",
        RunResult::new(MissionState::Verifying),
        false,
    );
    state.intake = registry(TimeLimit::UNBOUNDED);
    schedule_intake_once(&state);
    assert_eq!(reports(&state).len(), 1, "{other} was not reported");
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn a_run_whose_brief_was_claimed_again_elsewhere_is_quiesced_not_cancelled() {
    let root = tempfile::tempdir().unwrap();
    let state = empty_book(root.path(), "[agent.007]\nhandler = \"mock-agent\"\n");
    let mission_id = started_quiet(&state, "brief-moved").await;
    let hold = run_hold(&state, &mission_id).unwrap();
    let launched = state.intake.run(&hold.id).unwrap().unwrap();
    assert_eq!(
        launched.brief,
        Some(BriefGeneration::new(mission_id.as_str(), 1)),
        "the Run is launched under the claim that placed it"
    );
    assert!(state.runs.lock().unwrap().contains_key(&mission_id));

    // This Station's claim lapses, the brief is queued again and another Station claims it.
    let lapsed = lapse_brief_lease(&state, &mission_id);
    assert_eq!(
        state.intake.recover(&lapsed, 3, "elsewhere").unwrap(),
        Some(LeaseRecovery::Requeued)
    );
    let again = state
        .intake
        .claim_with_lease(
            Some(&mission_id),
            "elsewhere",
            crate::directorates::registry::store::DEFAULT_LEASE,
            LeaseMeta::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(again.number(), 2);

    // A step that leaves the Station (a gate request, a tracker write) is refused from here on.
    assert!(matches!(
        brief_held(&state, &mission_id),
        Err(RunError::BriefMoved {
            generation: 2,
            launched: 1,
            ..
        })
    ));

    // The Run's own lease is untouched, yet its next renewal is the end of its acting.
    renew_run_leases(&state);
    assert!(
        !state.runs.lock().unwrap().contains_key(&mission_id),
        "the harness is detached from this Station"
    );
    let record = state.intake.run(&hold.id).unwrap().unwrap();
    assert!(
        !record.status.is_closed(),
        "the Run is not cancelled or ended: {record:?}"
    );
    assert_eq!(record.lost, None);
    assert_eq!(record.station, state.station_id.as_str());
    assert_eq!(record.fence, hold.fence);
    assert_eq!(
        record.brief, launched.brief,
        "its evidence is kept as it was"
    );

    let fenced = state
        .intake
        .timeline_events("G")
        .unwrap()
        .into_iter()
        .find(|event| event.kind == "run" && event.action == "fenced")
        .expect("the lost brief is on the Mission's timeline");
    assert_eq!(fenced.run.as_deref(), Some(hold.id.as_str()));
    let cause = &fenced.detail[TimelineDetailKey::Reason];
    assert!(cause.contains("elsewhere"), "{cause}");
    assert!(cause.contains("generation 2"), "{cause}");
    assert!(cause.contains("generation 1"), "{cause}");
    assert!(cause.contains("not cancelled"), "{cause}");
    assert_eq!(fenced.detail[TimelineDetailKey::Control], "lease renewal");
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn a_reentered_window_is_not_settled_with_the_previous_windows_outcome() {
    use crate::directorates::registry::brief_data::SleeperOrigin;
    use crate::directorates::registry::store::Reentry;

    let root = tempfile::tempdir().unwrap();
    let (state, mission_id) = verifying(root.path(), "reentered").await;
    // The window's Run is judged failed and its brief filed so.
    let verdict = MissionVerdict::new(
        OutcomeVerdict::FailedVerification,
        "person-m",
        state.clock.now() as f64,
        None,
    );
    state
        .intake
        .record_verdict("G", &mission_id, &verdict)
        .unwrap();
    verdicts::settle_held(&state);
    wait_for_state(&state, &mission_id, MissionState::Failed).await;
    let filed = state.intake.filed_brief(&mission_id).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Failed, "{filed:?}");

    // The standing brief is entered again for the next window, whose Run is not registered yet.
    let queued = state
        .intake
        .requeue_failed(&mission_id, &|filed| {
            let mut next = filed.clone();
            next.data.sleeper = Some(SleeperOrigin {
                operation: "G".to_owned(),
                name: "daily".to_owned(),
                window: "20261202T0300Z".to_owned(),
                manual: None,
                event: None,
                standing: true,
                resume: false,
                definition: None,
                sweep: None,
            });
            next
        })
        .unwrap();
    assert!(matches!(queued, Reentry::Queued(_)), "{queued:?}");

    // Observing the ended Mission must not file the previous window's outcome on it.
    assert!(!file_settled_brief(&state, &mission_id).unwrap());
    let filed = state.intake.filed_brief(&mission_id).unwrap().unwrap();
    assert_eq!(
        filed.state,
        crate::BriefState::New,
        "left for dispatch: {filed:?}"
    );
    assert!(filed.outcome.is_none(), "{filed:?}");
    assert!(state.intake.lease(&mission_id).unwrap().is_none());
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

/// A Sleeper's brief for the window `20261202T0300Z` that another Station (`away`) claimed before
/// its claim ran out, the latest Run of its Mission ended done and recorded for `answered`.
fn sleepers_claim_left_behind(
    state: &DaemonState,
    name: &str,
    standing: bool,
    answered: Option<&str>,
) -> String {
    let mut brief = pinned_brief(&format!("window-{name}-{}", std::process::id()), &[]);
    brief.data.sleeper = Some(crate::directorates::registry::brief_data::SleeperOrigin {
        operation: "G".to_owned(),
        name: name.to_owned(),
        window: "20261202T0300Z".to_owned(),
        manual: None,
        event: None,
        standing,
        resume: false,
        definition: None,
        sweep: None,
    });
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    state
        .intake
        .claim_with_lease(
            Some(key.as_str()),
            "away",
            Duration::from_nanos(1),
            LeaseMeta::mission(&key),
        )
        .unwrap()
        .expect("the brief is claimed");
    let mut new = NewRun::builder(format!("run-{key}"), &key, "away")
        .operation("G")
        .number(1, None);
    if let Some(answered) = answered {
        new = new.window(answered);
    }
    let opened = state
        .intake
        .open_run(new.build(), Duration::from_secs(600))
        .unwrap();
    let update = RunUpdate::default()
        .result(RunResult::new(MissionState::Done))
        .status(RunStatus::Ended);
    state
        .intake
        .update_run(&opened.id, "away", opened.fence, update)
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    key
}

fn an_expired_claim_takes_the_outcome_of_its_own_window_only(state: &DaemonState) {
    let next = sleepers_claim_left_behind(state, "next", true, Some("20261201T0300Z"));
    let same = sleepers_claim_left_behind(state, "same", true, Some("20261202T0300Z"));
    // The Runs of a Sleeper that is not standing record no window.
    let ordinary = sleepers_claim_left_behind(state, "ordinary", false, None);

    assert!(schedule_intake_once(state));

    let filed = |key: &str| state.intake.filed_brief(key).unwrap().unwrap();
    for key in [&same, &ordinary] {
        let filed = filed(key);
        assert_eq!(
            filed.state,
            crate::BriefState::Done,
            "its Run ended it: {filed:?}"
        );
        assert_eq!(
            filed.outcome.as_ref().map(crate::MissionOutcome::state),
            Some("done")
        );
    }
    // Queued again, and taken here or waiting for a place.
    let filed = filed(&next);
    assert!(
        matches!(filed.state.as_str(), "new" | "claimed"),
        "filed with the last window's outcome: {filed:?}"
    );
    assert!(filed.outcome.is_none(), "{filed:?}");
    let holder = state.intake.lease(&next).unwrap();
    assert!(
        holder.is_none_or(|lease| lease.station() != "away"),
        "the lapsed claim is given up"
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn an_expired_claim_takes_the_outcome_of_its_own_window_only_on_the_file_registry() {
    let root = tempfile::tempdir().unwrap();
    let state = empty_book(root.path(), AGENTS);
    an_expired_claim_takes_the_outcome_of_its_own_window_only(&state);
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn an_expired_claim_takes_the_outcome_of_its_own_window_only_on_sqlite() {
    let root = tempfile::tempdir().unwrap();
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let mut state = empty_book(root.path(), AGENTS);
    state.intake = Arc::new(crate::SqlRegistry::open(&store.location()).unwrap());
    super::publish_station_check_in(&state);
    an_expired_claim_takes_the_outcome_of_its_own_window_only(&state);
}

#[tokio::test]
async fn a_live_stations_claim_whose_run_ended_is_settled_at_renewal() {
    let root = tempfile::tempdir().unwrap();
    let (state, mission_id) = verifying(root.path(), "ended-claim").await;
    // The Registry holds the Run ended, yet this Station's book still keeps the Mission live.
    let hold = run_hold(&state, &mission_id).unwrap();
    state
        .intake
        .update_run(
            &hold.id,
            &state.station_id,
            hold.fence,
            RunUpdate::default()
                .status(RunStatus::Ended)
                .result(RunResult::new(MissionState::Done)),
        )
        .unwrap();
    assert!(state.intake.lease(&mission_id).unwrap().is_some());

    schedule_intake_once(&state);

    let filed = state.intake.filed_brief(&mission_id).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Done, "{filed:?}");
    assert!(state.intake.lease(&mission_id).unwrap().is_none());
    assert!(
        state.missions.lock().unwrap().get(&mission_id).is_none(),
        "the stale book entry is dropped"
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn a_verifying_runs_claim_is_renewed_not_settled() {
    let root = tempfile::tempdir().unwrap();
    let (state, mission_id) = verifying(root.path(), "still-verifying").await;
    let before = state.intake.lease(&mission_id).unwrap().unwrap();
    // The claim is due for renewal.
    state
        .intake
        .renew(&mission_id, &state.station_id, Duration::from_secs(1))
        .unwrap();

    schedule_intake_once(&state);

    let lease = state.intake.lease(&mission_id).unwrap().unwrap();
    assert!(
        lease.expires() > before.expires() - 1.0,
        "renewed: {lease:?}"
    );
    assert!(lease.expires() - unix_now() > 30.0, "{lease:?}");
    let filed = state.intake.filed_brief(&mission_id).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Claimed, "{filed:?}");
    let mission = state.missions.lock().unwrap().get(&mission_id).cloned();
    assert_eq!(mission.map(|m| m.state), Some(MissionState::Verifying));
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn a_verifying_mission_on_a_station_stopped_on_purpose_is_not_reported_until_the_mark_ends() {
    use crate::directorates::registry::reports::ReportFilter;

    let root = tempfile::tempdir().unwrap();
    let mut state = empty_book(root.path(), AGENTS);
    let mut limits = RegistryLimits::default();
    limits.stations.gone_dark_after = Seconds(Duration::from_millis(10));
    limits.stations.verifying_gone_after = TimeLimit::secs(0);
    state.intake = Arc::new(
        FileRegistry::builder(root.path().join("registry"))
            .limits(limits)
            .build(),
    );
    left_behind(
        &state,
        "stopped",
        RunResult::new(MissionState::Verifying),
        false,
    );
    state.intake.check_in("away", Default::default()).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let reports = |state: &DaemonState| {
        state
            .intake
            .reports(&ReportFilter::default())
            .unwrap()
            .into_iter()
            .filter(|report| report.kind == "verifying_gone")
            .count()
    };
    state
        .intake
        .stop_station("away", Some(Duration::from_secs(600)), "deploy", "alice")
        .unwrap();
    schedule_intake_once(&state);
    assert_eq!(
        reports(&state),
        0,
        "a stop on purpose is not a Station gone"
    );
    // The mark ends and the Station is still silent: reported as always, from its last check-in.
    state.intake.resume_station("away").unwrap();
    schedule_intake_once(&state);
    assert_eq!(reports(&state), 1);
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
async fn a_lapsed_lease_of_a_station_stopped_on_purpose_is_not_recovered_until_the_mark_ends() {
    let root = tempfile::tempdir().unwrap();
    let state = empty_book(root.path(), AGENTS);
    let key = left_behind(&state, "lost", RunResult::new(MissionState::Working), false);
    // Its Run's own lease has lapsed too, as the Station's stop left it: with no mark the
    // Headquarters recovers the Mission.
    let run = state.intake.latest_run(&key).unwrap().unwrap();
    state
        .intake
        .renew_run(&run.id, "away", run.fence, Duration::from_nanos(1))
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    state
        .intake
        .stop_station("away", Some(Duration::from_secs(600)), "deploy", "alice")
        .unwrap();
    schedule_intake_once(&state);
    let held = state.intake.filed_brief(&key).unwrap().unwrap();
    assert_eq!(
        held.state,
        crate::BriefState::Claimed,
        "not given to another Station"
    );
    let run = state.intake.latest_run(&key).unwrap().unwrap();
    assert!(
        !run.status.is_closed(),
        "its Run is not declared lost: {run:?}"
    );
    assert_eq!(
        state.intake.lease(&key).unwrap().unwrap().station(),
        "away",
        "the lease stays its own, lapsed"
    );
    // The mark ends: the lapsed lease is recovered as it always was.
    state.intake.resume_station("away").unwrap();
    schedule_intake_once(&state);
    assert_ne!(
        state
            .intake
            .lease(&key)
            .unwrap()
            .map(|lease| lease.station().to_owned())
            .as_deref(),
        Some("away"),
        "recovered once the mark ended"
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

/// A book whose Registry keeps the Missions of a Station that is off for `keep`, and a Mission
/// that the marked Station `away` left behind with every lease lapsed.
fn left_by_a_stopped_station(
    root: &Path,
    agents: &str,
    name: &str,
    keep: TimeLimit,
) -> (DaemonState, String) {
    let mut state = empty_book(root, agents);
    let mut limits = RegistryLimits::default();
    limits.stations.stop_keeps_work = keep;
    state.intake = Arc::new(
        FileRegistry::builder(root.join("registry-keeps"))
            .limits(limits)
            .build(),
    );
    publish_station_check_in(&state);
    state.intake.check_in("away", Default::default()).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    let key = left_behind(&state, name, RunResult::new(MissionState::Working), false);
    let run = state.intake.latest_run(&key).unwrap().unwrap();
    state
        .intake
        .renew_run(&run.id, "away", run.fence, Duration::from_nanos(1))
        .unwrap();
    state
        .intake
        .stop_station("away", Some(Duration::from_secs(600)), "deploy", "alice")
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    (state, key)
}

#[tokio::test]
async fn a_long_stop_gives_a_mission_to_another_station_and_keeps_one_nobody_else_could_take() {
    let holder = |state: &DaemonState, key: &str| {
        state
            .intake
            .lease(key)
            .unwrap()
            .map(|lease| lease.station().to_owned())
    };
    // Within the time a stop keeps its work, nothing moves.
    let root = tempfile::tempdir().unwrap();
    let agents = "[agent.007]\nhandler = \"mock-agent\"\n";
    let (state, key) =
        left_by_a_stopped_station(root.path(), agents, "short", TimeLimit::secs(600));
    schedule_intake_once(&state);
    assert_eq!(holder(&state, &key).as_deref(), Some("away"));
    state.stopping.store(true, Ordering::Release);

    // Past it this Station, which could do the work, has it.
    let root = tempfile::tempdir().unwrap();
    let (state, key) = left_by_a_stopped_station(root.path(), agents, "long", TimeLimit::secs(0));
    schedule_intake_once(&state);
    assert_eq!(holder(&state, &key).as_deref(), Some("test"));
    assert!(state.intake.station_stop("away").unwrap().is_some());
    state.stopping.store(true, Ordering::Release);

    // No Station could take it: it waits for the one that is stopped, and its Run is not lost.
    let root = tempfile::tempdir().unwrap();
    let nobody = "[agent.007]\nhandler = \"nobody-has-it\"\n";
    let (state, key) = left_by_a_stopped_station(root.path(), nobody, "none", TimeLimit::secs(0));
    schedule_intake_once(&state);
    assert_eq!(holder(&state, &key).as_deref(), Some("away"));
    let run = state.intake.latest_run(&key).unwrap().unwrap();
    assert!(!run.status.is_closed(), "{run:?}");
    state.stopping.store(true, Ordering::Release);
}

#[tokio::test]
async fn a_marked_station_that_still_checks_in_hides_no_lapsed_lease() {
    let root = tempfile::tempdir().unwrap();
    let (state, key) = left_by_a_stopped_station(
        root.path(),
        "[agent.007]\nhandler = \"mock-agent\"\n",
        "alive",
        TimeLimit::secs(600),
    );
    // It is running: the lease lapsed for another reason than its stop.
    state.intake.check_in("away", Default::default()).unwrap();
    assert!(state.intake.station_stop("away").unwrap().is_some());
    schedule_intake_once(&state);
    assert_ne!(
        state
            .intake
            .lease(&key)
            .unwrap()
            .map(|lease| lease.station().to_owned())
            .as_deref(),
        Some("away")
    );
    state.stopping.store(true, Ordering::Release);
}

#[tokio::test]
async fn a_station_back_from_a_stop_renews_its_leases_before_its_check_in_ends_the_mark() {
    let root = tempfile::tempdir().unwrap();
    let (state, mission_id) = verifying(root.path(), "back").await;
    lapse_brief_lease(&state, &mission_id);
    let expires = |state: &DaemonState| state.intake.lease(&mission_id).unwrap().unwrap().expires();
    // A start with no mark leaves a lapsed lease to be judged as always.
    stopped::take_up(&state);
    assert!(expires(&state) < unix_now());
    state
        .intake
        .stop_station(
            &state.station_id,
            Some(Duration::from_secs(600)),
            "deploy",
            "alice",
        )
        .unwrap();
    stopped::take_up(&state);
    assert!(expires(&state) > unix_now() + 100.0);
    state.stopping.store(true, Ordering::Release);
}

/// A Mission whose harness is lost while its Station lives has its brief queued again on the
/// Registry `location` names, whose clock counts milliseconds: the lease this Station lets lapse
/// is one the Registry has moved past by the next try.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
async fn a_lost_run_is_queued_again_on(location: &str) {
    use crate::directorates::registry::sql::SqlRegistry;

    let root = tempfile::tempdir().unwrap();
    let mut state = empty_book(root.path(), AGENTS);
    state.intake = Arc::new(SqlRegistry::open(location).unwrap());
    // This Registry has not heard of the Station yet; a brief is placed on one it has.
    super::publish_station_check_in(&state);
    let mut brief = pinned_brief(&format!("lease-lost-{}", std::process::id()), &[]);
    brief.role = Some("writer".to_owned());
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    schedule_queued_once(&state).await;
    let mission_id = brief.key();
    wait_for_verifying(&state, &mission_id).await;

    recovery::give_up(&state, &mission_id, None, "its harness was killed");

    let queued = state.intake.list_new().unwrap();
    assert!(
        queued.iter().any(|queued| queued.key() == mission_id),
        "the brief was not queued again: {:?}",
        state.intake.filed_brief(&mission_id)
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tokio::test]
#[cfg(any(feature = "sqlite", feature = "postgres"))]
async fn a_lost_run_is_queued_again_on_a_sql_registry() {
    #[cfg(feature = "sqlite")]
    {
        let store = crate::directorates::registry::suite::SqliteStore::new();
        a_lost_run_is_queued_again_on(&store.location()).await;
    }
    #[cfg(feature = "postgres")]
    match crate::directorates::registry::suite::PostgresStore::new() {
        Some(store) => a_lost_run_is_queued_again_on(&store.location()).await,
        None => eprintln!(
            "skipped the PostgreSQL run: {} is not set",
            crate::directorates::registry::suite::POSTGRES_URL_ENV
        ),
    }
}

/// A login round on the Registry `location` names runs at the database's clock, whichever way this
/// Station's own is wrong.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
fn a_login_round_runs_at_the_databases_clock_on(location: &str) {
    use crate::directorates::registry::sql::SqlRegistry;

    let root = tempfile::tempdir().unwrap();
    let mut state = empty_book(root.path(), AGENTS);
    state.intake = Arc::new(SqlRegistry::open(location).unwrap());
    for skew in [600_i64, -600] {
        state.clock = super::Clock(Arc::new(move || unix_now() as i64 + skew));
        let at = super::logins::round_now(&state);
        assert!(
            (at - unix_now()).abs() < 30.0,
            "a Station {skew} s off runs its round {} s off the database",
            at - unix_now()
        );
    }
}

#[test]
#[cfg(any(feature = "sqlite", feature = "postgres"))]
fn a_login_round_runs_at_the_databases_clock_on_a_sql_registry() {
    #[cfg(feature = "sqlite")]
    {
        let store = crate::directorates::registry::suite::SqliteStore::new();
        a_login_round_runs_at_the_databases_clock_on(&store.location());
    }
    #[cfg(feature = "postgres")]
    if let Some(store) = crate::directorates::registry::suite::PostgresStore::new() {
        a_login_round_runs_at_the_databases_clock_on(&store.location());
    }
}
