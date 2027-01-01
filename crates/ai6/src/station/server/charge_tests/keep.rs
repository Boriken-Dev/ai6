//! Charges keep their area working: they are told of Missions that are stuck, a quiet area takes
//! no timer turn, and each kind of charge fixes what it finds with the tools of its scope.

use crate::directorates::m::mission::MissionState;
use std::time::Duration;

use serde_json::Value;

use super::station::{M_CHARGE, acting, headquarters_until, heard, kit, names_of, station_key};
use super::*;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::registry::reports::{ReportFilter, ReportScope};
use crate::directorates::registry::runs::RunStatus;

/// A Run of Mission `mission` of `operation` on `station`, left as the Registry would find it
/// after `how`: `lost` (its lease lapsed and it was lost), `verifying` (ended, awaiting a verdict),
/// `working` (under a live lease) or `blocked` (under a live lease).
pub(super) fn seed(
    state: &DaemonState,
    operation: &str,
    station: &str,
    mission: &str,
    how: &str,
) -> RunRecord {
    let id = format!("run-{mission}");
    let ttl = match how {
        "lost" => Duration::from_millis(1),
        _ => Duration::from_secs(600),
    };
    let opened = state
        .intake
        .open_run(
            NewRun::builder(id.as_str(), mission, station)
                .operation(operation)
                .handle(format!("{operation}-1.1"))
                .build(),
            ttl,
        )
        .unwrap();
    let result = match how {
        "verifying" => "verifying",
        "blocked" => "blocked",
        _ => "working",
    };
    let mut update = RunUpdate::default().result(RunResult::new(result));
    if how == "ended" {
        update = update.status(RunStatus::Ended);
    }
    let written = state
        .intake
        .update_run(&id, station, opened.fence, update)
        .unwrap();
    if how == "lost" {
        std::thread::sleep(Duration::from_millis(20));
        return state.intake.lose_run(&id, "Station went dark").unwrap();
    }
    written
}

/// What `key` was woken with that is a `stuck` event about `mission`.
fn stuck_of(key: &str, mission: &str) -> Vec<Value> {
    heard(key, "stuck")
        .into_iter()
        .filter(|detail| detail["mission"] == mission)
        .collect()
}

fn listen(key: &str) {
    acting(key.to_owned(), |_, _| {});
}

/// A charge that reads its board at each event. One whose turn calls no tool has not acted, and is
/// given the events again once the wait that turn left is over.
fn reading(key: &str) {
    acting(key.to_owned(), |tools, _| {
        tools.call("board", serde_json::json!({}));
    });
}

/// Rounds of a Station that come further apart than the wait a failed turn leaves: each round finds
/// the waits of M's charge, the Station's and `tag`'s over.
async fn rounds_past_waits(state: &DaemonState, tag: &str, station: &str) {
    let scopes = ["m".to_owned(), format!("station:{station}"), scope(tag)];
    for _ in 0..40 {
        for scope in &scopes {
            state.charges.end_wait_of(scope);
        }
        charges::tend(state, true, true).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mission_whose_run_is_lost_wakes_ms_and_its_stations_charge_once() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("k1", "stn-k1");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_run_lost_after = 0\n", true),
        "",
    );
    let (st_key, m_key, op_key) = (
        station_key(station),
        charges::run_key(&ChargeScope::M),
        key(tag),
    );
    for key in [&st_key, &m_key, &op_key] {
        reading(key);
    }
    let operation = names_of(tag);
    seed(&state, &operation, station, "lost-k1", "lost");
    // Another Station's Mission is not this Station's to be told of, but it is M's.
    seed(&state, &operation, "elsewhere", "lost-k1-far", "lost");

    headquarters_until(&state, "M and the Station are told", || {
        !stuck_of(&m_key, "lost-k1").is_empty()
            && !stuck_of(&st_key, "lost-k1").is_empty()
            && !stuck_of(&m_key, "lost-k1-far").is_empty()
    })
    .await;
    rounds_past_waits(&state, tag, station).await;
    for key in [&m_key, &st_key] {
        let told = stuck_of(key, "lost-k1");
        assert_eq!(told.len(), 1, "{key}: told once: {told:?}");
        assert_eq!(told[0]["condition"], "run-lost");
        assert!(told[0]["since"].as_f64().is_some() && told[0]["why"].as_str().is_some());
        assert_eq!(told[0]["station"], station);
    }
    assert!(
        stuck_of(&st_key, "lost-k1-far").is_empty(),
        "another Station's Mission is not the Station's"
    );
    assert_eq!(stuck_of(&m_key, "lost-k1-far").len(), 1);
    // The Operation's charge is told of its own Operation's Missions too.
    assert_eq!(stuck_of(&op_key, "lost-k1").len(), 1);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_verifying_wakes_its_operations_charge_and_m_but_not_another_stations() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("k2", "stn-k2");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_verifying_after = 0\n", true),
        "",
    );
    let (st_key, m_key, op_key) = (
        station_key(station),
        charges::run_key(&ChargeScope::M),
        key(tag),
    );
    for key in [&st_key, &m_key, &op_key] {
        reading(key);
    }
    seed(
        &state,
        &names_of(tag),
        "elsewhere",
        "verifying-k2",
        "verifying",
    );

    headquarters_until(&state, "the Operation's charge and M are told", || {
        !stuck_of(&op_key, "verifying-k2").is_empty()
            && !stuck_of(&m_key, "verifying-k2").is_empty()
    })
    .await;
    rounds_past_waits(&state, tag, station).await;
    for key in [&op_key, &m_key] {
        let told = stuck_of(key, "verifying-k2");
        assert_eq!(told.len(), 1, "{key}: {told:?}");
        assert_eq!(told[0]["condition"], "verifying");
    }
    assert!(stuck_of(&st_key, "verifying-k2").is_empty());
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_threshold_of_none_turns_a_stuck_condition_off() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("k3", "stn-k3");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_run_lost_after = \"none\"\n", false),
        "",
    );
    let st_key = station_key(station);
    listen(&st_key);
    let operation = names_of(tag);
    seed(&state, &operation, station, "lost-k3", "lost");
    for _ in 0..40 {
        charges::tend(&state, false, true).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(stuck_of(&st_key, "lost-k3").is_empty());

    // The same Mission, with the threshold set, is flagged on the next look.
    drop(state);
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_run_lost_after = 0\n", false),
        "",
    );
    tend_until(&state, "the Mission is flagged", || {
        !stuck_of(&st_key, "lost-k3").is_empty()
    })
    .await;
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_charge_takes_no_timer_turn_and_wakes_again_when_a_mission_opens() {
    let root = tempfile::tempdir().unwrap();
    let tag = "k4";
    // A timer of a second while open, none while idle (the default).
    let state = station(root.path(), tag, "test", "wake_every = 1\n", "");
    charges::tend(&state, false, true).await;
    assert!(state.charges.is_live(&scope(tag)));
    tend_for(&state, 150).await;
    assert!(
        calls(&key(tag)).is_empty() && turns(&state, tag) == 0,
        "nothing is open, so no timer turn: {:?}",
        calls(&key(tag))
    );

    // A Mission opens in the Operation's area.
    seed(&state, &names_of(tag), "elsewhere", "open-k4", "working");
    tend_until(&state, "a timer turn", || turns(&state, tag) == 1).await;
    let first = calls(&key(tag));
    assert!(
        first[0].text.contains("\"timer\"")
            && first[0].text.contains("\"open_work\": true")
            && first[0].text.contains("missions_by_state"),
        "{}",
        first[0].text
    );
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_reports_how_long_ago_its_last_turn_ended() {
    let root = tempfile::tempdir().unwrap();
    let tag = "k10";
    let state = station(
        root.path(),
        tag,
        "test",
        "wake_every = 4
",
        "",
    );
    charges::tend(&state, false, true).await;
    let ages = state.charges.turn_ages(unix_now());
    assert_eq!(ages[0].scope, scope(tag).as_str());
    assert!(ages[0].last_turn_ended.is_none(), "no turn has ended yet");

    state
        .intake
        .wake_charge_now(&scope(tag), "person-1")
        .unwrap();
    tend_until(&state, "the person's turn", || turns(&state, tag) == 1).await;
    let ages = state.charges.turn_ages(unix_now() + 100.0);
    let age = ages[0].age_secs.expect("a turn has ended");
    assert!((100.0..160.0).contains(&age), "{age}");
    charges::close_all(&state).await;
}

/// What the charge's timer counts from after a person's ask has been answered by a turn, with
/// `settings` on its record.
async fn timer_base_after_a_wake_now(tag: &str, settings: &str) -> Option<f64> {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), tag, "test", settings, "");
    charges::tend(&state, false, true).await;
    state
        .intake
        .wake_charge_now(&scope(tag), "person-1")
        .unwrap();
    tend_until(&state, "the person's turn", || turns(&state, tag) == 1).await;
    let told = calls(&key(tag));
    assert!(
        told.iter().any(|call| call.text.contains("\"control\"")),
        "{told:?}"
    );
    let base = state.charges.timer_from(&scope(tag));
    charges::close_all(&state).await;
    base
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wake_now_leaves_the_timer_where_it_was_unless_the_record_says_it_restarts_it() {
    assert_eq!(
        timer_base_after_a_wake_now("k8", "wake_every = 4\n").await,
        None,
        "the timer still counts from the claim, as if the person had not asked"
    );
    assert!(
        timer_base_after_a_wake_now("k9", "wake_every = 4\nwake_restarts_timer = true\n")
            .await
            .is_some(),
        "the record asks for the timer to restart at the person's turn"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_looks_at_a_charge_whose_lease_lapsed_or_whose_turn_did_not_run() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("k5", "stn-k5");
    let state = kit(
        root.path(),
        tag,
        station,
        (
            "stuck_charge_after = 0
",
            true,
        ),
        "",
    );
    // The Operation's charge was claimed by a Station that then went dark.
    state
        .intake
        .claim_charge(
            &scope(tag),
            &format!("k{tag}"),
            "gone-station",
            Duration::from_millis(1),
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(30));
    let m = state.roster.charges().get("m").cloned().unwrap();
    let looking = state.clone();
    let survey = tokio::task::spawn_blocking(move || {
        charges::area::survey(&looking, &m, &mut BTreeMap::new(), unix_now())
    })
    .await
    .unwrap();
    let lapsed: Vec<_> = survey
        .stuck
        .iter()
        .filter(|stuck| stuck.condition == "charge-lapsed")
        .collect();
    assert_eq!(lapsed.len(), 1, "{:?}", survey.stuck);
    assert_eq!(lapsed[0].charge.as_deref(), Some(scope(tag).as_str()));

    // Another charge's own look does not include the charges: only M watches them.
    let operation = state.roster.charges().get(&scope(tag)).cloned().unwrap();
    let looking = state.clone();
    let survey = tokio::task::spawn_blocking(move || {
        charges::area::survey(&looking, &operation, &mut BTreeMap::new(), unix_now())
    })
    .await
    .unwrap();
    assert!(survey.stuck.is_empty(), "{:?}", survey.stuck);
}

// ---- The tools a charge fixes its area with ----

use serde_json::json;

use super::station::{answered, audits, call};
use crate::station::server::head_of_station::tests::{lease_mission, start};

/// A Mission of `operation` whose Station went dark: a claimed brief with a lapsed lease and a
/// lost Run. Answers the Mission's key.
pub(super) fn seed_dark(state: &DaemonState, operation: &str, id: &str) -> String {
    let brief: crate::directorates::registry::store::Brief = serde_json::from_value(json!({
        "title": "work", "id": id, "source": "test", "operation": operation,
    }))
    .unwrap();
    state.intake.submit_brief(&brief).unwrap();
    let key = brief.key();
    let meta = crate::LeaseMeta {
        mission_id: Some((key).to_string()),
        operation: Some((operation).to_string()),
        ..crate::LeaseMeta::default()
    };
    state
        .intake
        .claim_with_lease(Some(&key), "elsewhere", Duration::from_millis(1), meta)
        .unwrap()
        .expect("the brief is claimed");
    seed(state, operation, "elsewhere", &key, "lost");
    key
}

fn audit_actions(state: &DaemonState, actor: &str, action: &str) -> Vec<String> {
    state
        .intake
        .audit_records()
        .unwrap()
        .iter()
        .filter(|record| record.actor == actor && record.action == action)
        .map(|record| record.operation.clone())
        .collect()
}

fn tool_names(key: &str) -> Vec<String> {
    super::station::TOOL_NAMES.lock().unwrap()[key].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_settles_lost_missions_of_any_operation_and_the_board_shows_them_settled() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("k6", "stn-k6");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_run_lost_after = 0\n", true),
        "",
    );
    let m_key = charges::run_key(&ChargeScope::M);
    let settling = m_key.clone();
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "stuck" && event["detail"]["condition"] == "run-lost" {
            call(
                tools,
                &settling,
                "settle_mission",
                json!({
                    "mission": event["detail"]["mission"],
                    "outcome": "failed",
                    "reason": "its Station went dark",
                }),
            );
            call(tools, &settling, "board", json!({}));
        }
    });
    // Two Missions of two Operations, neither this Station's own.
    let ours = seed_dark(&state, &names_of(tag), "k6-a");
    let other = seed_dark(&state, "OTHER", "k6-b");

    headquarters_until(&state, "M settles both", || {
        answered(&m_key, "settle_mission").len() == 2
    })
    .await;
    for answer in answered(&m_key, "settle_mission") {
        assert!(answer.contains("\"settled\":\"failed\""), "{answer}");
    }
    for key in [&ours, &other] {
        let filed = state.intake.filed_brief(key).unwrap().unwrap();
        assert_eq!(filed.state, crate::BriefState::Failed, "{key}");
        assert_eq!(filed.outcome.as_ref().unwrap().state(), "lost");
        let run = state.intake.latest_run(key).unwrap().unwrap();
        assert_eq!(run.result.unwrap().state, MissionState::Failed, "{key}");
    }
    // Audited with M as the actor, in each Operation, before it was done.
    let mut operations = audit_actions(&state, "charge:m", "mission.settle");
    operations.sort();
    assert_eq!(operations, [names_of(tag), "OTHER".to_owned()]);
    // The board M reads after the second settle lists neither. Each event's handler reads the board, and
    // under load the two handlers can interleave, so wait for both reads and judge the one that saw both
    // settles rather than whichever answered last.
    headquarters_until(&state, "M reads the board twice", || {
        answered(&m_key, "board").len() >= 2
    })
    .await;
    let boards = answered(&m_key, "board");
    assert!(
        boards
            .iter()
            .any(|board| !board.contains("k6-a") && !board.contains("k6-b")),
        "{boards:?}"
    );
    for tool in [
        "board",
        "mission_detail",
        "settle_mission",
        "retry_mission",
        "resume_mission",
        "cancel_mission",
        "wake_charge",
        "notify_person",
        "verify_mission",
        "redispatch",
        "raise_flag",
    ] {
        assert!(tool_names(&m_key).contains(&tool.to_owned()), "{tool}");
    }
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_decides_a_verifying_mission_of_an_operation_with_no_charge_and_may_tell_a_person_instead()
 {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("k7", "stn-k7");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_verifying_after = 0\n", true),
        "",
    );
    let m_key = charges::run_key(&ChargeScope::M);
    let acts = m_key.clone();
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "stuck" && event["detail"]["condition"] == "verifying" {
            let mission = &event["detail"]["mission"];
            if mission == "v-notify" {
                call(
                    tools,
                    &acts,
                    "notify_person",
                    json!({
                        "title": "A Mission waits for its outcome",
                        "text": "Operation NOCH has no charge, so nobody verifies it.",
                    }),
                );
            } else {
                call(
                    tools,
                    &acts,
                    "verify_mission",
                    json!({ "mission": mission, "decision": "done", "reason": "read back" }),
                );
            }
        }
    });
    // An Operation with no charge on the roster.
    seed(&state, "NOCH", "elsewhere", "v-notify", "verifying");
    seed(&state, "NOCH", "elsewhere", "v-decide", "verifying");

    headquarters_until(&state, "M acts on both", || {
        answered(&m_key, "notify_person").len() == 1
            && answered(&m_key, "verify_mission").len() == 1
    })
    .await;
    // Told a person: a Report of M's own scope, and nothing confirmed.
    let notices = state
        .intake
        .reports(&ReportFilter::all().in_scope(ReportScope::M))
        .unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].title.contains("waits for its outcome"));
    let waiting = state.intake.latest_run("v-notify").unwrap().unwrap();
    assert!(waiting.verdict.is_none(), "{waiting:?}");
    // Decided: a verdict by M, which a person's replaces.
    let decided = state.intake.latest_run("v-decide").unwrap().unwrap();
    assert_eq!(decided.verdict.as_ref().unwrap().by, "charge:m");
    assert_eq!(
        audit_actions(&state, "charge:m", "mission.verify"),
        ["NOCH"]
    );
    assert_eq!(audits(&state, "charge.notified"), 1);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_station_charge_retries_its_own_stalled_mission_and_is_refused_outside_its_station() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("k8", "stn-k8");
    let state = kit(root.path(), tag, station, ("", false), "");
    let st_key = station_key(station);
    let operation = names_of(tag);
    let acts = st_key.clone();
    let far = "k8-far";
    acting(st_key.clone(), move |tools, event| {
        if event["kind"] == "control" && event["detail"]["note"] == "work" {
            for (tool, arguments) in [
                ("retry_mission", json!({ "mission": "k8-own" })),
                (
                    "settle_mission",
                    json!({ "mission": far, "outcome": "failed", "reason": "x" }),
                ),
                ("retry_mission", json!({ "mission": far })),
                ("mission_detail", json!({ "mission": far })),
                (
                    "verify_mission",
                    json!({ "mission": "k8-own", "decision": "done", "reason": "x" }),
                ),
            ] {
                call(tools, &acts, tool, arguments);
            }
        }
    });
    // A stalled Mission this Station holds, and another Station's lost one.
    lease_mission(&state, &operation, "k8-own");
    start(&state, "k8-own").await;
    state
        .missions
        .lock()
        .unwrap()
        .transition(
            "k8-own",
            crate::directorates::m::mission::MissionState::Stalled,
        )
        .unwrap();
    seed(&state, &operation, "elsewhere", far, "lost");

    charges::tend(&state, false, true).await;
    super::station::wake(&state, &format!("station:{station}"), "work");
    tend_until(&state, "the Station's charge acts", || {
        answered(&st_key, "mission_detail").len() == 1
    })
    .await;
    let retried = answered(&st_key, "retry_mission");
    assert!(retried[0].contains("\"retried\":true"), "{retried:?}");
    assert_eq!(
        state.missions.lock().unwrap().get("k8-own").unwrap().state,
        crate::directorates::m::mission::MissionState::Queued,
        "the stalled Mission is queued for its next run"
    );
    assert_eq!(
        audit_actions(
            &state,
            &format!("charge:station:{station}"),
            "mission.retry"
        ),
        [operation]
    );
    // Outside its Station, every tool answers as if the Mission did not exist.
    for (tool, answer) in [
        (
            "settle_mission",
            answered(&st_key, "settle_mission").remove(0),
        ),
        ("retry_mission", retried[1].clone()),
        (
            "mission_detail",
            answered(&st_key, "mission_detail").remove(0),
        ),
    ] {
        assert!(
            answer.contains("not a Mission of your Station"),
            "{tool}: {answer}"
        );
    }
    assert!(
        state.intake.latest_run(far).unwrap().unwrap().status
            == crate::directorates::registry::runs::RunStatus::Lost
    );
    // It has no tool to decide an Operation's outcome.
    assert!(!tool_names(&st_key).contains(&"verify_mission".to_owned()));
    assert!(
        answered(&st_key, "verify_mission")
            .iter()
            .all(|a| a.starts_with("ERROR")
                || a.contains("unknown")
                || a.contains("not found")
                || a.contains("tool"))
    );
    for tool in [
        "board",
        "mission_detail",
        "settle_mission",
        "retry_mission",
        "resume_mission",
        "notify_person",
    ] {
        assert!(tool_names(&st_key).contains(&tool.to_owned()), "{tool}");
    }
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_operation_charge_settles_its_own_missions_and_not_another_operations() {
    let root = tempfile::tempdir().unwrap();
    let tag = "k9";
    let state = station(root.path(), tag, "test", "stuck_run_lost_after = 0\n", "");
    let op_key = key(tag);
    let acts = op_key.clone();
    acting(op_key.clone(), move |tools, event| {
        if event["kind"] == "stuck" {
            call(
                tools,
                &acts,
                "settle_mission",
                json!({ "mission": event["detail"]["mission"], "outcome": "failed", "reason": "dark" }),
            );
        }
        if event["kind"] == "control" {
            call(
                tools,
                &acts,
                "settle_mission",
                json!({ "mission": "k9-foreign", "outcome": "failed", "reason": "dark" }),
            );
        }
    });
    let ours = seed_dark(&state, &names_of(tag), "k9-own");
    let foreign = seed_dark(&state, "OTHER", "k9-foreign");
    // The foreign key as the stand-in names it.
    assert!(foreign.contains("k9-foreign"));

    charges::tend(&state, false, true).await;
    tend_until(&state, "its own Mission is settled", || {
        state
            .intake
            .filed_brief(&ours)
            .unwrap()
            .is_some_and(|filed| filed.state == crate::BriefState::Failed)
    })
    .await;
    control(&state, tag, "try the foreign one");
    tend_until(&state, "the foreign one is refused", || {
        answered(&op_key, "settle_mission")
            .iter()
            .any(|answer| answer.contains("not a Mission of your Operation"))
    })
    .await;
    assert_eq!(
        state.intake.filed_brief(&foreign).unwrap().unwrap().state,
        crate::BriefState::Claimed,
        "another Operation's Mission is untouched"
    );
    assert!(tool_names(&op_key).contains(&"retry_mission".to_owned()));
    charges::close_all(&state).await;
}

// ---- Acts are checked before they are taken, and text does not cross unchecked ----

use crate::directorates::registry::charges::{ChargeFailing, ChargeLogEntry, ChargeUpdate};
use crate::station::server::charges::keep::AreaDesk;

/// A desk for the charge of `scope`, kept by `agent`, on `state`.
fn desk(state: &DaemonState, scope: ChargeScope, agent: &str) -> AreaDesk {
    AreaDesk::new(state.clone(), scope, agent)
}

async fn off_the_workers<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work).await.unwrap()
}

/// A Mission of `operation` whose Station holds a brief claim that is still live and whose Run
/// is lost. Answers the Mission's key.
fn seed_live_claim(state: &DaemonState, operation: &str, id: &str) -> String {
    let brief: crate::directorates::registry::store::Brief = serde_json::from_value(json!({
        "title": "work", "id": id, "source": "test", "operation": operation,
    }))
    .unwrap();
    state.intake.submit_brief(&brief).unwrap();
    let key = brief.key();
    let meta = crate::LeaseMeta {
        mission_id: Some((key).to_string()),
        operation: Some((operation).to_string()),
        ..crate::LeaseMeta::default()
    };
    state
        .intake
        .claim_with_lease(Some(&key), "elsewhere", Duration::from_secs(600), meta)
        .unwrap()
        .expect("the brief is claimed");
    seed(state, operation, "elsewhere", &key, "lost");
    key
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settling_refuses_before_changing_anything_while_the_briefs_lease_is_live() {
    let root = tempfile::tempdir().unwrap();
    let tag = "n1";
    let state = station(root.path(), tag, "test", "", "");
    charges::tend(&state, false, true).await;
    let operation = names_of(tag);
    let key = seed_live_claim(&state, &operation, "n1-live");
    let own = desk(
        &state,
        ChargeScope::Operation(operation.clone()),
        &format!("k{tag}"),
    );

    let (settling, mission) = (own.clone(), key.clone());
    let refused =
        off_the_workers(move || settling.settle(&mission, "failed", "it looks dark")).await;
    let refused = refused.unwrap_err();
    assert!(refused.contains("has not lapsed"), "{refused}");
    // Nothing was audited or changed: the Run still reports its Mission queued, the brief is
    // still claimed.
    assert!(audit_actions(&state, &own.actor(), "mission.settle").is_empty());
    let run = state.intake.latest_run(&key).unwrap().unwrap();
    assert_eq!(run.result.unwrap().state, MissionState::Queued);
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Claimed
    );
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_act_whose_audit_cannot_be_written_is_not_taken() {
    let root = tempfile::tempdir().unwrap();
    let tag = "n2";
    let state = station(root.path(), tag, "test", "", "");
    charges::tend(&state, false, true).await;
    let operation = names_of(tag);
    let key = seed_dark(&state, &operation, "n2-dark");
    let own = desk(
        &state,
        ChargeScope::Operation(operation),
        &format!("k{tag}"),
    );

    // The audit log cannot be written: its directory is a file.
    let audit = root.path().join("registry").join("audit");
    let _ = std::fs::remove_dir_all(&audit);
    std::fs::write(&audit, b"not a directory").unwrap();

    let (settling, mission) = (own.clone(), key.clone());
    let refused = off_the_workers(move || settling.settle(&mission, "failed", "dark")).await;
    let refused = refused.unwrap_err();
    assert!(
        refused.contains("audit record could not be written"),
        "{refused}"
    );
    let run = state.intake.latest_run(&key).unwrap().unwrap();
    assert_eq!(
        run.result.unwrap().state,
        MissionState::Queued,
        "the Run was not touched"
    );
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Claimed
    );
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_is_refused_once_the_charge_no_longer_holds_its_lease() {
    let root = tempfile::tempdir().unwrap();
    let tag = "n3";
    let state = station(root.path(), tag, "test", "", "");
    charges::tend(&state, false, true).await;
    let operation = names_of(tag);
    let key = seed_dark(&state, &operation, "n3-dark");
    let own = desk(
        &state,
        ChargeScope::Operation(operation),
        &format!("k{tag}"),
    );

    // The lease lapses (the Station stopped renewing it).
    let held = record(&state, tag);
    state
        .intake
        .update_charge(
            &scope(tag),
            &held.station,
            held.fence,
            Some(Duration::from_nanos(1)),
            ChargeUpdate::default(),
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(30));

    let (settling, mission) = (own.clone(), key.clone());
    let refused = off_the_workers(move || settling.settle(&mission, "failed", "dark")).await;
    assert!(refused.unwrap_err().contains("no longer holds its lease"));
    assert!(
        own.retry(&key, None)
            .await
            .unwrap_err()
            .contains("no longer holds its lease")
    );
    assert!(audit_actions(&state, &own.actor(), "mission.settle").is_empty());
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Claimed
    );
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_whose_holder_renewed_is_not_given_up() {
    let root = tempfile::tempdir().unwrap();
    let tag = "n4";
    let state = station(root.path(), tag, "test", "", "");
    let operation = names_of(tag);
    // The holder has renewed its lease since the Run was read as unheld.
    let run = seed(&state, &operation, "elsewhere", "n4-held", "working");
    let own = desk(
        &state,
        ChargeScope::Operation(operation),
        &format!("k{tag}"),
    );
    let refused = own.lose_unheld(&run, "looked dark").unwrap_err();
    assert!(refused.contains("could not be given up"), "{refused}");
    let after = state.intake.run(&run.id).unwrap().unwrap();
    assert_eq!(after.status, RunStatus::Active);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn text_from_an_operation_crosses_to_another_charge_only_as_a_code_or_through_a_compartment()
{
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n5", "stn-n5");
    let state = kit(root.path(), tag, station, ("", true), "");
    let operation = names_of(tag);
    // The Operation has a Mission on this Station, so each may wake the other's charge.
    seed(&state, &operation, station, "n5-live", "working");
    charges::tend(&state, true, true).await;
    assert!(state.charges.is_live("m") && state.charges.is_live(&scope(tag)));
    let op_desk = desk(
        &state,
        ChargeScope::Operation(operation.clone()),
        &format!("k{tag}"),
    );
    let target = format!("station:{station}");

    // An Operation's charge wakes a Station's with no note or a code, never prose.
    let (waking, to) = (op_desk.clone(), target.clone());
    let free =
        off_the_workers(move || waking.wake(&to, Some("the build is red, please fix"), None)).await;
    assert!(
        free.unwrap_err()
            .contains("does not go to a Station's charge")
    );
    let (waking, to) = (op_desk.clone(), target.clone());
    off_the_workers(move || waking.wake(&to, Some("run-lost"), None))
        .await
        .unwrap();
    let (waking, to) = (op_desk.clone(), target.clone());
    off_the_workers(move || waking.wake(&to, None, None))
        .await
        .unwrap();

    // M relaying text it read in another Operation reaches this Operation's charge only through
    // a compartment; none is configured, so it is refused, and nothing was delivered.
    let m_desk = desk(&state, ChargeScope::M, &format!("m{tag}"));
    let before = state
        .intake
        .charge(&scope(tag))
        .unwrap()
        .unwrap()
        .controls
        .len();
    let (waking, to) = (m_desk.clone(), scope(tag));
    let refused =
        off_the_workers(move || waking.wake(&to, Some("they said X"), Some("OTHER"))).await;
    assert!(refused.unwrap_err().contains("no compartment"));
    let after = state
        .intake
        .charge(&scope(tag))
        .unwrap()
        .unwrap()
        .controls
        .len();
    assert_eq!(before, after);
    // Its own words, or text from the target's own Operation, go through, audited.
    let (waking, to, own) = (m_desk.clone(), scope(tag), operation.clone());
    off_the_workers(move || waking.wake(&to, Some("look at the board"), None))
        .await
        .unwrap();
    let (waking, to) = (m_desk.clone(), scope(tag));
    off_the_workers(move || waking.wake(&to, Some("same Operation"), Some(&own)))
        .await
        .unwrap();
    assert_eq!(audit_actions(&state, "charge:m", "charge.wake").len(), 2);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_station_charge_is_given_no_operation_reason_in_events_or_tools() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n6", "stn-n6");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_blocked_after = 0\nstuck_run_lost_after = 0\n", false),
        "",
    );
    let operation = names_of(tag);
    // A blocked Mission whose hold text is an Agent's words, and a lost one an earlier charge
    // settled with its reason.
    let held = seed(&state, &operation, station, "n6-held", "blocked");
    state
        .intake
        .update_run(
            &held.id,
            station,
            held.fence,
            RunUpdate::default().result(
                RunResult::new(MissionState::Blocked).reason(Some("SECRET-HOLD-TEXT".to_owned())),
            ),
        )
        .unwrap();
    seed(&state, &operation, station, "n6-lost", "lost");
    state
        .intake
        .settle_results(
            "n6-lost",
            None,
            &RunResult::new(MissionState::Stalled).reason(Some("SECRET-CHARGE-REASON".to_owned())),
            &RunResult::new(MissionState::Abandoned),
        )
        .unwrap();

    let charge = state
        .roster
        .charges()
        .get(&format!("station:{station}"))
        .cloned()
        .unwrap();
    let looking = state.clone();
    let survey = off_the_workers(move || {
        charges::area::survey(&looking, &charge, &mut BTreeMap::new(), unix_now())
    })
    .await;
    assert!(!survey.stuck.is_empty());
    for stuck in &survey.stuck {
        let event = serde_json::to_string(&charges::area::stuck_detail(stuck, unix_now())).unwrap();
        assert!(!event.contains("SECRET"), "{event}");
    }
    let station_desk = desk(
        &state,
        ChargeScope::Station(station.to_owned()),
        &format!("s{tag}"),
    );
    let reading = station_desk.clone();
    let board = off_the_workers(move || reading.board(None, None))
        .await
        .unwrap();
    assert!(!board.contains("SECRET"), "{board}");
    for mission in ["n6-held", "n6-lost"] {
        let (reading, mission) = (station_desk.clone(), mission.to_owned());
        let detail = off_the_workers(move || reading.state_of(&mission))
            .await
            .unwrap();
        assert!(!detail.contains("SECRET"), "{detail}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_withdraws_a_queued_mission_and_settles_one_whose_station_is_dark() {
    let root = tempfile::tempdir().unwrap();
    let tag = "n7";
    let state = station(root.path(), tag, "test", "", "");
    charges::tend(&state, false, true).await;
    let operation = names_of(tag);
    let own = desk(
        &state,
        ChargeScope::Operation(operation.clone()),
        &format!("k{tag}"),
    );

    let queued: crate::directorates::registry::store::Brief = serde_json::from_value(json!({
        "title": "work", "id": "n7-queued", "source": "test", "operation": operation,
    }))
    .unwrap();
    state.intake.submit_brief(&queued).unwrap();
    let answer = own.cancel(&queued.key(), "no longer wanted").await.unwrap();
    assert!(answer.contains("\"withdrawn\":true"), "{answer}");
    assert_eq!(
        state
            .intake
            .filed_brief(&queued.key())
            .unwrap()
            .unwrap()
            .state,
        crate::BriefState::Failed
    );
    assert!(state.intake.list_new().unwrap().is_empty());
    assert_eq!(
        audit_actions(&state, &own.actor(), "mission.cancel"),
        std::slice::from_ref(&operation)
    );

    let dark = seed_dark(&state, &operation, "n7-dark");
    let answer = own.cancel(&dark, "its Station is gone").await.unwrap();
    assert!(answer.contains("\"settled\":\"failed\""), "{answer}");
    assert_eq!(
        state.intake.filed_brief(&dark).unwrap().unwrap().state,
        crate::BriefState::Failed
    );
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_is_told_of_a_charge_whose_last_turn_did_not_run_from_a_field_not_prose() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n8", "stn-n8");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_charge_after = 0\n", true),
        "",
    );
    let scope_name = format!("station:{station}");
    let held = state
        .intake
        .claim_charge(
            &scope_name,
            &format!("s{tag}"),
            "elsewhere",
            Duration::from_secs(600),
        )
        .unwrap();
    let write = |kind: &str, text: &str| {
        state
            .intake
            .update_charge(
                &scope_name,
                "elsewhere",
                held.fence,
                None,
                ChargeUpdate::default().log(ChargeLogEntry::new(kind, text, 1.0)),
            )
            .unwrap();
    };
    // Prose that merely says it is not enough.
    write("turn", "woke for control but took no turn: it only says so");
    let m = state.roster.charges().get("m").cloned().unwrap();
    let looking = state.clone();
    let charge = m.clone();
    let survey = off_the_workers(move || {
        charges::area::survey(&looking, &charge, &mut BTreeMap::new(), unix_now())
    })
    .await;
    assert!(
        survey
            .stuck
            .iter()
            .all(|stuck| stuck.condition != "charge-failing")
    );
    write(
        "turn-refused",
        "woke for control but took no turn: the harness did not start",
    );
    let looking = state.clone();
    let survey = off_the_workers(move || {
        charges::area::survey(&looking, &m, &mut BTreeMap::new(), unix_now())
    })
    .await;
    assert!(
        survey
            .stuck
            .iter()
            .any(|stuck| stuck.condition == "charge-failing"
                && stuck.charge.as_deref() == Some(scope_name.as_str())),
        "{:?}",
        survey.stuck
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settling_a_window_with_no_run_does_not_write_its_reason_on_the_last_ones() {
    let root = tempfile::tempdir().unwrap();
    let tag = "n9";
    let state = station(root.path(), tag, "test", "", "");
    charges::tend(&state, false, true).await;
    let operation = names_of(tag);
    let own = desk(
        &state,
        ChargeScope::Operation(operation.clone()),
        &format!("k{tag}"),
    );
    let brief: crate::directorates::registry::store::Brief = serde_json::from_value(json!({
        "title": "work", "id": "n9-window", "source": "test", "operation": operation,
        "data": {"sleeper": {
            "operation": operation, "name": "daily", "window": "20261202T0300Z",
            "standing": true,
        }},
    }))
    .unwrap();
    assert!(brief.data.sleeper.is_some(), "{brief:?}");
    state.intake.submit_brief(&brief).unwrap();
    let key = brief.key();
    let meta = crate::LeaseMeta {
        mission_id: Some(key.clone()),
        operation: Some(operation.clone()),
        ..crate::LeaseMeta::default()
    };
    state
        .intake
        .claim_with_lease(Some(&key), "elsewhere", Duration::from_millis(1), meta)
        .unwrap()
        .expect("the brief is claimed");
    // The last window's Run, whose loss left it reporting a Mission queued again.
    let new = NewRun::builder("n9-last", key.as_str(), "elsewhere")
        .operation(operation.as_str())
        .window("20261201T0300Z")
        .build();
    state
        .intake
        .open_run(new, Duration::from_millis(1))
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    state.intake.lose_run("n9-last", "gone dark").unwrap();

    let (settling, mission) = (own.clone(), key.clone());
    let answer =
        off_the_workers(move || settling.settle(&mission, "failed", "THIS-WINDOW is stuck"))
            .await
            .unwrap();
    assert!(answer.contains("\"settled\":\"failed\""), "{answer}");
    let filed = state.intake.filed_brief(&key).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Failed, "{filed:?}");
    let last = state.intake.run("n9-last").unwrap().unwrap();
    let result = last.result.unwrap();
    assert_eq!(result.state, MissionState::Abandoned, "{result:?}");
    assert_eq!(result.reason.as_deref(), Some("superseded"));
    charges::close_all(&state).await;
}

/// Opens a closed Run `number` of `mission` that reports `result`.
fn closed_run(state: &DaemonState, station: &str, mission: &str, number: u32, result: &str) {
    let id = format!("{mission}-{number}");
    let opened = state
        .intake
        .open_run(
            NewRun::builder(id.as_str(), mission, station)
                .operation("OP")
                .number(number, None)
                .build(),
            Duration::from_secs(600),
        )
        .unwrap();
    state
        .intake
        .update_run(
            &id,
            station,
            opened.fence,
            RunUpdate::default()
                .result(RunResult::new(result))
                .status(RunStatus::Ended),
        )
        .unwrap();
}

fn result_of(state: &DaemonState, mission: &str, number: u32) -> String {
    state
        .intake
        .run(&format!("{mission}-{number}"))
        .unwrap()
        .unwrap()
        .result
        .unwrap()
        .state
        .to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ended_mission_whose_earlier_runs_report_work_is_healed_at_start_and_by_the_survey() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("h1", "stn-h1");
    let state = kit(root.path(), tag, station, ("", true), "");
    for number in [1, 2] {
        closed_run(&state, station, "heal-start", number, "verifying");
    }
    closed_run(&state, station, "heal-start", 3, "done");

    let starting = state.clone();
    off_the_workers(move || charges::area::heal_at_start(&starting)).await;
    assert_eq!(result_of(&state, "heal-start", 1), "abandoned");
    assert_eq!(result_of(&state, "heal-start", 2), "abandoned");
    assert_eq!(result_of(&state, "heal-start", 3), "done");
    assert_eq!(
        audit_actions(&state, &format!("station:{station}"), "run.heal").len(),
        1
    );

    // A Mission that ended before the survey is healed by it, and shown as nothing open.
    for number in [1, 2] {
        closed_run(&state, station, "heal-survey", number, "verifying");
    }
    closed_run(&state, station, "heal-survey", 3, "done");
    let m = state.roster.charges().get("m").cloned().unwrap();
    let looking = state.clone();
    let survey = off_the_workers(move || {
        charges::area::survey(&looking, &m, &mut BTreeMap::new(), unix_now())
    })
    .await;
    assert!(survey.missions.is_empty(), "{:?}", survey.missions);
    assert_eq!(result_of(&state, "heal-survey", 1), "abandoned");
    assert_eq!(result_of(&state, "heal-survey", 2), "abandoned");
    assert_eq!(audit_actions(&state, "charge:m", "run.heal").len(), 1);
}

/// What the logbook of the charge `tag` says of its turns, oldest first.
pub(super) fn turn_lines(state: &DaemonState, tag: &str) -> Vec<String> {
    record(state, tag)
        .logbook
        .iter()
        .filter(|entry| entry.kind == "turn" || entry.kind == "turn-refused")
        .map(|entry| entry.text.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_carries_the_api_status_and_message_into_the_logbook_and_the_degraded_detail()
{
    let root = tempfile::tempdir().unwrap();
    let tag = "e1";
    ENDINGS.lock().unwrap().insert(
        key(tag),
        AgentEvent::new(
            "failed",
            Some("HTTP 529 overloaded_error: the model is overloaded".to_owned()),
        ),
    );
    let state = station(root.path(), tag, "test", "failing_after = 1\n", "");
    charges::tend(&state, false, true).await;
    control(&state, tag, "look");
    tend_until(&state, "the failed turn", || turns(&state, tag) == 1).await;
    let lines = turn_lines(&state, tag);
    assert!(
        lines[0]
            .contains("the turn ended failed: HTTP 529 overloaded_error: the model is overloaded"),
        "{lines:?}"
    );
    let found = charge_degradations(&state);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].reason.contains("HTTP 529 overloaded_error"),
        "{}",
        found[0].reason
    );
    ENDINGS.lock().unwrap().remove(&key(tag));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_limit_turn_carries_its_status_and_reset() {
    let root = tempfile::tempdir().unwrap();
    let tag = "e2";
    let mut limited = AgentEvent::new(
        "limit",
        Some("429 rate_limit_error: the five hour window is used".to_owned()),
    );
    let mut hit = coqui_acp_api::LimitHit::new(1_000);
    hit.bucket = Some("five_hour".to_owned());
    hit.resets_at = Some(4_000_000_000);
    hit.retry_after = Some(Duration::from_secs(30));
    limited.limit = Some(hit);
    ENDINGS.lock().unwrap().insert(key(tag), limited);
    let state = station(root.path(), tag, "test", "", "");
    charges::tend(&state, false, true).await;
    control(&state, tag, "look");
    tend_until(&state, "the limit turn", || turns(&state, tag) == 1).await;
    let lines = turn_lines(&state, tag);
    assert!(
        lines[0]
            .contains("the turn ended limit: 429 rate_limit_error: the five hour window is used"),
        "{lines:?}"
    );
    assert!(
        lines[0].contains("bucket five_hour")
            && lines[0].contains("resets at 4000000000")
            && lines[0].contains("retry after 30s"),
        "{lines:?}"
    );
    ENDINGS.lock().unwrap().remove(&key(tag));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_launch_error_reaches_the_turn_refused_entry_and_the_degraded_detail() {
    let root = tempfile::tempdir().unwrap();
    let tag = "e3";
    let state = station(
        root.path(),
        tag,
        "test",
        "failing_after = 1\n",
        "MOCK_CHARGE_START = \"refuse\"",
    );
    charges::tend(&state, false, true).await;
    control(&state, tag, "look");
    let refused = |state: &DaemonState| {
        turn_lines(state, tag)
            .iter()
            .any(|line| line.contains("took no turn"))
    };
    tend_until(&state, "the refused turn", || refused(&state)).await;
    let lines = turn_lines(&state, tag);
    assert!(
        lines[0].contains("no capacity to launch the harness"),
        "{lines:?}"
    );
    let found = charge_degradations(&state);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0]
            .reason
            .contains("no capacity to launch the harness"),
        "{}",
        found[0].reason
    );
    charges::close_all(&state).await;
}

fn wake_degradations(state: &DaemonState) -> Vec<crate::directorates::m::placement::Degradation> {
    health::degradations(state)
        .into_iter()
        .filter(|found| found.kind == "charge-wake")
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_record_carries_the_next_wake_deadline_after_each_turn() {
    let root = tempfile::tempdir().unwrap();
    let tag = "v1";
    let state = station(
        root.path(),
        tag,
        "test",
        "wake_every = 3600\nwake_every_idle = 7200\nwake_restarts_timer = true\n",
        "",
    );
    charges::tend(&state, false, true).await;
    // The deadline is written as soon as the charge is held: its claim and the interval.
    let first = record(&state, tag);
    let due = first.next_wake.expect("a deadline before any turn");
    assert!(
        (due - 3600.0 - first.opened_at).abs() < 30.0
            || (due - 7200.0 - first.opened_at).abs() < 30.0,
        "{due} from {}",
        first.opened_at
    );
    for round in 1..=2 {
        control(&state, tag, "look");
        tend_until(&state, "a turn", || turns(&state, tag) == round).await;
        tend_until(&state, "its deadline moved", || {
            let kept = record(&state, tag);
            kept.last_wake.is_some_and(|woke| {
                kept.next_wake.is_some_and(|due| {
                    (due - woke - 3600.0).abs() < 1e-3 || (due - woke - 7200.0).abs() < 1e-3
                })
            })
        })
        .await;
    }
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_with_no_timer_has_no_deadline() {
    let root = tempfile::tempdir().unwrap();
    let tag = "v2";
    let state = station(
        root.path(),
        tag,
        "test",
        "wake_every = \"none\"\nwake_every_idle = \"none\"\n",
        "",
    );
    charges::tend(&state, false, true).await;
    control(&state, tag, "look");
    tend_until(&state, "a turn", || turns(&state, tag) == 1).await;
    assert_eq!(record(&state, tag).next_wake, None);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_past_its_next_wake_by_wake_missed_after_degrades_the_station_naming_it() {
    let root = tempfile::tempdir().unwrap();
    let tag = "v3";
    // No turn can start (the hour has no room), so the timer wake that falls due is missed.
    let state = station(
        root.path(),
        tag,
        "test",
        "wake_every = 1\nwake_every_idle = 1\nwake_missed_after = 1\nmax_turns_per_hour = 0\n",
        "",
    );
    charges::tend(&state, false, true).await;
    assert!(wake_degradations(&state).is_empty(), "not due yet");
    tend_until(&state, "the wake is flagged missed", || {
        !wake_degradations(&state).is_empty()
    })
    .await;
    let found = wake_degradations(&state);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].subject, scope(tag));
    assert!(
        found[0].reason.contains("next wake was due")
            && found[0].reason.contains("no turn started"),
        "{}",
        found[0].reason
    );
    state.charges.wait_of_until(&scope(tag), unix_now() + 100.0);
    assert!(
        wake_degradations(&state).is_empty(),
        "held back, not missed"
    );
    // Evidence only: it changed nothing about the schedule.
    assert_eq!(turns(&state, tag), 0);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wake_missed_after_of_none_never_flags_the_charge() {
    let root = tempfile::tempdir().unwrap();
    let tag = "v4";
    let state = station(
        root.path(),
        tag,
        "test",
        "wake_every = 1\nwake_every_idle = 1\nwake_missed_after = \"none\"\nmax_turns_per_hour = 0\n",
        "",
    );
    charges::tend(&state, false, true).await;
    tend_for(&state, 200).await;
    assert!(
        record(&state, tag)
            .next_wake
            .is_some_and(|due| due < unix_now() - 1.0),
        "the wake is well past due"
    );
    assert!(wake_degradations(&state).is_empty());
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_is_told_of_a_charge_that_missed_its_wake_while_holding_its_lease() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("v5", "stn-v5");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_charge_after = 0\nwake_missed_after = 1\n", true),
        "",
    );
    let held = state
        .intake
        .claim_charge(
            &scope(tag),
            &format!("s{tag}"),
            "elsewhere",
            Duration::from_secs(600),
        )
        .unwrap();
    state
        .intake
        .update_charge(
            &scope(tag),
            "elsewhere",
            held.fence,
            None,
            ChargeUpdate::default().next_wake(Some(unix_now() - 100.0)),
        )
        .unwrap();
    let m = state.roster.charges().get("m").cloned().unwrap();
    let looking = state.clone();
    let survey = off_the_workers(move || {
        charges::area::survey(&looking, &m, &mut BTreeMap::new(), unix_now())
    })
    .await;
    assert!(
        survey
            .stuck
            .iter()
            .any(|stuck| stuck.condition == "charge-wake-missed"
                && stuck.charge.as_deref() == Some(scope(tag).as_str())),
        "{:?}",
        survey.stuck
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_is_not_told_of_a_charge_that_waits_for_its_accounts_limit_to_end() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("v6", "stn-v6");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_charge_after = 60\nwake_missed_after = 60\n", true),
        "",
    );
    let held = state
        .intake
        .claim_charge(
            &scope(tag),
            &format!("s{tag}"),
            "elsewhere",
            Duration::from_secs(600),
        )
        .unwrap();
    let now = unix_now();
    let back = now + 100.0;
    state
        .intake
        .update_charge(
            &scope(tag),
            "elsewhere",
            held.fence,
            None,
            ChargeUpdate::default()
                .log(ChargeLogEntry::new(
                    "turn-refused",
                    "woke for control but took no turn: no route has room",
                    now - 5000.0,
                ))
                .next_wake(Some(now - 5000.0))
                .turn_failure(ChargeFailing::new("no route has room").retry_after(back))
                .turn_ended(true),
        )
        .unwrap();
    let m = state.roster.charges().get("m").cloned().unwrap();
    let told = |at: f64| {
        let (looking, charge) = (state.clone(), m.clone());
        async move {
            off_the_workers(move || {
                charges::area::survey(&looking, &charge, &mut BTreeMap::new(), at)
            })
            .await
            .stuck
            .into_iter()
            .filter(|stuck| stuck.charge.as_deref() == Some(scope(tag).as_str()))
            .map(|stuck| stuck.condition)
            .collect::<Vec<_>>()
        }
    };
    assert!(told(now).await.is_empty(), "it waits");
    assert!(told(back + 1.0).await.is_empty(), "the limit just ended");
    assert_eq!(told(back + 70.0).await, ["charge-failing"]);
    assert_eq!(told(back + 130.0).await, ["charge-wake-missed"]);
}

/// Makes `state` follow the configuration under `root`, so an edit applied by `reload::poll` reaches
/// what the charges read.
pub(super) fn reloadable(root: &Path, state: &mut DaemonState) {
    use crate::directorates::m::config::{ConfigProvider, FileProvider};
    use crate::station::server::reload::LiveConfig;
    let source: Arc<dyn ConfigProvider> = Arc::new(FileProvider::new(root));
    let snapshot = source.load(&state.station_id).unwrap();
    state.roster = Arc::new(snapshot.roster.clone());
    state.config = Arc::new(LiveConfig::new(
        source,
        &state.station_id,
        snapshot,
        state.roster.clone(),
        None,
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charges_standing_orders_reach_every_wake_and_an_edit_applies_at_the_next() {
    let root = tempfile::tempdir().unwrap();
    let tag = "o1";
    let mut state = station(
        root.path(),
        tag,
        "test",
        "orders = \"Retake on failure while the subject is open.\"\n",
        "",
    );
    reloadable(root.path(), &mut state);
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the first turn", || turns(&state, tag) == 1).await;
    let first = calls(&key(tag)).last().unwrap().text.clone();
    assert!(
        first.contains("Retake on failure while the subject is open."),
        "{first}"
    );
    assert!(first.contains("standing orders"));

    // The edit is read at the next wake, with no restart.
    let file = root.path().join("charges.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replace(
            "Retake on failure while the subject is open.",
            "Report any control that was not applied.",
        ),
    )
    .unwrap();
    assert!(crate::station::server::reload::poll(&state));
    charges::tend(&state, false, true).await;
    control(&state, tag, "two");
    tend_until(&state, "the second turn", || turns(&state, tag) == 2).await;
    let last = calls(&key(tag)).last().unwrap().text.clone();
    assert!(
        last.contains("Report any control that was not applied."),
        "{last}"
    );
    assert!(!last.contains("Retake on failure"), "{last}");
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_with_no_orders_is_woken_with_none() {
    let root = tempfile::tempdir().unwrap();
    let tag = "o2";
    let state = station(root.path(), tag, "test", "", "");
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the first turn", || turns(&state, tag) == 1).await;
    assert!(
        !calls(&key(tag))
            .last()
            .unwrap()
            .text
            .contains("standing orders")
    );
    charges::close_all(&state).await;
}

/// Rewrites the charge's Agent `agent`, which `station` writes with one handler, as one listing
/// `routes`: each a model and the `ROUTE` mark its Runs carry in their environment, on the stand-in
/// handler unless the mark starts with `ghost`, which names a handler this Station does not have.
pub(super) fn route_the_agent(root: &Path, agent: &str, routes: &[(&str, &str)]) {
    let file = root.join("agents.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let header = format!("[agent.{agent}]\nhandler = \"mock-charge\"\n");
    assert!(text.contains(&header), "{text}");
    let mut text = text.replace(&header, &format!("[agent.{agent}]\n"));
    for (model, mark) in routes {
        let handler = if mark.starts_with("ghost") {
            "ghost-handler"
        } else {
            "mock-charge"
        };
        text.push_str(&format!(
            "\n[[agent.{agent}.route]]\nhandler = \"{handler}\"\nmodel = \"{model}\"\n\
             env = {{ ROUTE = \"{mark}\" }}\n"
        ));
    }
    std::fs::write(file, text).unwrap();
}

/// Records the `ROUTE` mark of each Run the charge `tag` starts or resumes.
pub(super) fn marks_of(tag: &str) -> Arc<Mutex<Vec<String>>> {
    let marks = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = marks.clone();
    TURNS.lock().unwrap().insert(
        key(tag),
        Arc::new(move |_: &str, environment: &BTreeMap<String, String>| {
            seen.lock()
                .unwrap()
                .push(environment.get("ROUTE").cloned().unwrap_or_default());
        }),
    );
    marks
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_follows_a_changed_agent_route_at_its_next_wake() {
    let root = tempfile::tempdir().unwrap();
    let tag = "r8a";
    let mut state = station(root.path(), tag, "test", "", "");
    route_the_agent(root.path(), &format!("k{tag}"), &[("name-one", "a")]);
    reloadable(root.path(), &mut state);
    let marks = marks_of(tag);
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the first turn", || turns(&state, tag) == 1).await;
    let first = record(&state, tag).provider_id.unwrap();

    // The Agent's model changes: the kept Run keeps going until the next wake, which starts afresh.
    let file = root.path().join("agents.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replace("name-one", "name-two")
            .replace("ROUTE = \"a\"", "ROUTE = \"b\""),
    )
    .unwrap();
    assert!(crate::station::server::reload::poll(&state));
    charges::tend(&state, false, true).await;
    control(&state, tag, "two");
    tend_until(&state, "the second turn", || turns(&state, tag) == 2).await;
    assert_eq!(*marks.lock().unwrap(), ["a", "b"]);
    assert_ne!(record(&state, tag).provider_id.unwrap(), first, "a new Run");
    let kept = record(&state, tag);
    let fresh = kept
        .logbook
        .iter()
        .find(|entry| entry.kind == "fresh" && entry.text.contains("no longer names it"));
    assert!(fresh.is_some(), "{:?}", kept.logbook);
    TURNS.lock().unwrap().remove(&key(tag));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_on_a_route_with_no_room_moves_to_the_next_listed_route_with_a_fresh_run() {
    let root = tempfile::tempdir().unwrap();
    let tag = "r8b";
    let mut state = station(root.path(), tag, "test", "", "");
    route_the_agent(
        root.path(),
        &format!("k{tag}"),
        &[("name-one", "a"), ("name-two", "b")],
    );
    reloadable(root.path(), &mut state);
    let marks = marks_of(tag);
    // Its turn ends on a rate limit of the route it runs on.
    ENDINGS.lock().unwrap().insert(
        key(tag),
        AgentEvent::new(
            "limit",
            Some("429 rate_limit_error: the window is used".to_owned()),
        ),
    );
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the limited turn", || turns(&state, tag) == 1).await;
    ENDINGS.lock().unwrap().remove(&key(tag));
    control(&state, tag, "two");
    tend_until(&state, "the next turn", || turns(&state, tag) == 2).await;
    assert_eq!(*marks.lock().unwrap(), ["a", "b"], "the next listed route");
    let kept = record(&state, tag);
    assert!(
        kept.logbook
            .iter()
            .any(|entry| entry.kind == "fresh" && entry.text.contains("has no room")),
        "{:?}",
        kept.logbook
    );
    TURNS.lock().unwrap().remove(&key(tag));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_with_no_route_with_room_takes_no_turn_and_logs_each_routes_state() {
    let root = tempfile::tempdir().unwrap();
    let tag = "r8c";
    let mut state = station(root.path(), tag, "test", "", "");
    route_the_agent(
        root.path(),
        &format!("k{tag}"),
        &[("name-one", "a"), ("name-ghost", "ghost")],
    );
    reloadable(root.path(), &mut state);
    ENDINGS.lock().unwrap().insert(
        key(tag),
        AgentEvent::new("limit", Some("429 rate_limit_error".to_owned())),
    );
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the limited turn", || turns(&state, tag) == 1).await;
    ENDINGS.lock().unwrap().remove(&key(tag));
    control(&state, tag, "two");
    tend_until(&state, "the refused turn", || {
        turn_lines(&state, tag)
            .iter()
            .any(|line| line.contains("took no turn"))
    })
    .await;
    let refused = turn_lines(&state, tag)
        .into_iter()
        .find(|line| line.contains("took no turn"))
        .unwrap();
    assert!(refused.contains("no route of Agent"), "{refused}");
    assert!(refused.contains("ghost-handler"), "{refused}");
    assert!(refused.contains("limit"), "{refused}");
    assert_eq!(turns(&state, tag), 1, "no second turn was taken");
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_ends_the_standing_run_and_the_next_turn_starts_fresh_with_the_logbook() {
    use crate::directorates::registry::charges::ChargeWake;
    let root = tempfile::tempdir().unwrap();
    let tag = "rs1";
    let state = station(root.path(), tag, "test", "", "");
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the first turn", || turns(&state, tag) == 1).await;
    let before = record(&state, tag).provider_id.unwrap();

    // One restart waits; a second ask adds none.
    let asked = state
        .intake
        .restart_charge(&scope(tag), "person-1")
        .unwrap();
    assert!(matches!(asked, ChargeWake::Requested(_)), "{asked:?}");
    let again = state
        .intake
        .restart_charge(&scope(tag), "person-2")
        .unwrap();
    assert!(matches!(again, ChargeWake::Pending(_)), "{again:?}");
    assert_eq!(record(&state, tag).controls.len(), 1);

    tend_until(&state, "the turn after the restart", || {
        turns(&state, tag) == 2
    })
    .await;
    let kept = record(&state, tag);
    assert_ne!(kept.provider_id.unwrap(), before, "a new Run");
    assert!(kept.controls.is_empty(), "taken: {:?}", kept.controls);
    let kinds: Vec<&str> = kept
        .logbook
        .iter()
        .map(|entry| entry.kind.as_str())
        .collect();
    let restarted = kinds.iter().position(|kind| *kind == "restart").unwrap();
    assert!(
        kept.logbook[restarted].text.contains("person-1"),
        "{:?}",
        kept.logbook[restarted]
    );
    assert!(
        kinds[restarted..].contains(&"fresh"),
        "a fresh entry follows the restart: {kinds:?}"
    );
    // The new Run was started with the logbook, which names the restart.
    let started: Vec<_> = calls(&key(tag))
        .into_iter()
        .filter(|call| call.how == "start")
        .collect();
    assert_eq!(started.len(), 2, "{started:?}");
    assert!(
        started[1]
            .context
            .iter()
            .any(|line| line.contains("restarted it")),
        "{:?}",
        started[1].context
    );
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_leased_secret_a_charge_said_is_masked_in_its_logbook_entry() {
    let root = tempfile::tempdir().unwrap();
    let tag = "x1";
    let leased = "s3cr3t-value-123456";
    let unissued = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    ENDINGS.lock().unwrap().insert(
        key(tag),
        AgentEvent::new(
            "failed",
            Some(format!(
                "the API refused {leased}; and a page held {unissued}"
            )),
        ),
    );
    let state = station(
        root.path(),
        tag,
        "test",
        "failing_after = 1\n",
        &format!("API_TOKEN = \"{leased}\"\n"),
    );
    charges::tend(&state, false, true).await;
    control(&state, tag, "look");
    tend_until(&state, "the failed turn", || turns(&state, tag) == 1).await;
    let said = turn_lines(&state, tag).join("\n");
    assert!(
        said.contains("the API refused [redacted]; and a page held [redacted]"),
        "{said}"
    );
    assert!(!said.contains(leased) && !said.contains(unissued), "{said}");
    ENDINGS.lock().unwrap().remove(&key(tag));
    charges::close_all(&state).await;
}

// ---- M is the charge of charges ----

/// M's survey with `first_seen` kept across calls, as its charge keeps it.
async fn m_survey(
    state: &DaemonState,
    first_seen: BTreeMap<String, f64>,
) -> (charges::area::Survey, BTreeMap<String, f64>) {
    let m = state.roster.charges().get("m").cloned().unwrap();
    let looking = state.clone();
    off_the_workers(move || {
        let mut first_seen = first_seen;
        let survey = charges::area::survey(&looking, &m, &mut first_seen, unix_now());
        (survey, first_seen)
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_is_told_once_of_a_station_with_no_charge() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("p1", "stn-p1");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_charge_after = 0\n", true),
        "",
    );
    // A Station that checked in, with no `station:stn-p1x` record and no template.
    state
        .intake
        .check_in("stn-p1x", crate::wire::CheckIn::default())
        .unwrap();
    let (survey, seen) = m_survey(&state, BTreeMap::new()).await;
    let missing: Vec<_> = survey
        .stuck
        .iter()
        .filter(|stuck| stuck.condition == "charge-missing")
        .collect();
    assert_eq!(missing.len(), 1, "{:?}", survey.stuck);
    assert_eq!(missing[0].charge.as_deref(), Some("station:stn-p1x"));
    assert!(missing[0].why.contains("no charge"), "{}", missing[0].why);

    // The same gap stands under the same key and the same clock, so the charge is told once.
    let (again, _) = m_survey(&state, seen).await;
    let key = |survey: &charges::area::Survey| {
        survey
            .stuck
            .iter()
            .find(|stuck| stuck.condition == "charge-missing")
            .map(|stuck| (stuck.key.clone(), stuck.since))
    };
    assert_eq!(key(&survey), key(&again));
    // A Station with its own record is not a gap.
    assert!(survey.stuck.iter().all(|stuck| stuck.charge.as_deref()
        != Some(&format!("station:{station}"))
        || stuck.condition != "charge-missing"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_is_told_of_a_charge_no_station_claims() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("p2", "stn-p2");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_charge_after = 0\n", true),
        "",
    );
    let unclaimed = |survey: &charges::area::Survey| {
        survey.stuck.iter().any(|stuck| {
            stuck.condition == "charge-unclaimed"
                && stuck.charge.as_deref() == Some(scope(tag).as_str())
        })
    };
    let (survey, _) = m_survey(&state, BTreeMap::new()).await;
    assert!(unclaimed(&survey), "{:?}", survey.stuck);

    state
        .intake
        .claim_charge(
            &scope(tag),
            &format!("k{tag}"),
            "elsewhere",
            Duration::from_secs(600),
        )
        .unwrap();
    let (survey, _) = m_survey(&state, BTreeMap::new()).await;
    assert!(!unclaimed(&survey), "{:?}", survey.stuck);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_whose_agent_is_not_posted_says_so_when_nobody_claims_it() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("p4", "stn-p4");
    let (operation, agent) = names(tag);
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_charge_after = 0\n", true),
        "roster = [\"007\"]\n",
    );
    let scope_name = scope(tag);
    let charge = state.roster.charges().get(&scope_name).cloned().unwrap();
    let cover = charges::cover(
        &state,
        &ChargeScope::Operation(operation.clone()),
        Some(charge),
    );
    let reason = format!("its Agent {agent} is not posted to Operation \"{operation}\"");
    assert_eq!(cover.state, crate::wire::CoverageState::Unstartable);
    assert_eq!(cover.agent.as_deref(), Some(agent.as_str()));
    assert!(cover.lacks.is_empty(), "{:?}", cover.lacks);
    assert_eq!(cover.why, reason);
    let gap = charges::unowned::gap(&state, &operation).unwrap();
    assert!(
        gap.contains(&format!("is not posted to Operation \"{operation}\"")),
        "{gap}"
    );

    let (survey, _) = m_survey(&state, BTreeMap::new()).await;
    let stuck = survey
        .stuck
        .iter()
        .find(|stuck| {
            stuck.condition == "charge-unclaimed"
                && stuck.charge.as_deref() == Some(scope_name.as_str())
        })
        .unwrap_or_else(|| panic!("{:?}", survey.stuck));
    assert_eq!(stuck.key, format!("stuck:charge-unclaimed:{scope_name}"));
    assert_eq!(
        stuck.why,
        format!("no Station has claimed it in the 0s since it was first seen; {reason}")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_is_told_of_a_charge_whose_unacted_turns_reach_failing_after() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("p3", "stn-p3");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_charge_after = 0\nfailing_after = 2\n", true),
        "",
    );
    let scope_name = format!("station:{station}");
    let held = state
        .intake
        .claim_charge(
            &scope_name,
            &format!("s{tag}"),
            "elsewhere",
            Duration::from_secs(600),
        )
        .unwrap();
    // A turn that took no tool call ends `unacted`: the Registry counts it as failed.
    let unacted = |at: f64| {
        state
            .intake
            .update_charge(
                &scope_name,
                "elsewhere",
                held.fence,
                None,
                ChargeUpdate::default()
                    .log(ChargeLogEntry::new("turn", "woke for a stuck event", at))
                    .log(ChargeLogEntry::new(
                        "unacted",
                        "none of its tools answered a call",
                        at,
                    ))
                    .turn_ended(true),
            )
            .unwrap();
    };
    let failing = |survey: &charges::area::Survey| {
        survey.stuck.iter().any(|stuck| {
            stuck.condition == "charge-failing"
                && stuck.charge.as_deref() == Some(scope_name.as_str())
        })
    };
    unacted(10.0);
    let (survey, _) = m_survey(&state, BTreeMap::new()).await;
    assert!(
        !failing(&survey),
        "one turn is under failing_after: {:?}",
        survey.stuck
    );
    unacted(20.0);
    let (survey, _) = m_survey(&state, BTreeMap::new()).await;
    assert!(failing(&survey), "{:?}", survey.stuck);
    let told = survey
        .stuck
        .iter()
        .find(|stuck| stuck.condition == "charge-failing")
        .unwrap();
    assert!(told.why.contains("2 turns"), "{}", told.why);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_restarts_a_charge_audited_as_charge_m() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("p4", "stn-p4");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_run_lost_after = 0\n", true),
        "",
    );
    state
        .intake
        .claim_charge(
            &scope(tag),
            &format!("k{tag}"),
            "elsewhere",
            Duration::from_secs(600),
        )
        .unwrap();
    let m_key = charges::run_key(&ChargeScope::M);
    let (acts, target) = (m_key.clone(), scope(tag));
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "stuck" && event["detail"]["condition"] == "run-lost" {
            call(
                tools,
                &acts,
                "restart_charge",
                json!({"charge": target, "reason": "its Mission was lost"}),
            );
        }
    });
    seed_dark(&state, &names_of(tag), "p4-a");
    headquarters_until(&state, "M restarts the charge", || {
        !answered(&m_key, "restart_charge").is_empty()
    })
    .await;
    let answer = answered(&m_key, "restart_charge").remove(0);
    assert!(answer.contains("\"restarted\""), "{answer}");
    assert!(tool_names(&m_key).contains(&"propose_charge".to_owned()));
    let restarts: Vec<String> = state
        .intake
        .audit_records()
        .unwrap()
        .iter()
        .filter(|record| record.actor == "charge:m" && record.action == "charge.restart")
        .map(|record| record.target.clone())
        .collect();
    assert_eq!(restarts, [format!("{}: its Mission was lost", scope(tag))]);
    let record = state.intake.charge(&scope(tag)).unwrap().unwrap();
    assert!(
        record
            .controls
            .iter()
            .any(|control| control.restart && control.by == "charge:m"),
        "a restart is waiting, asked by charge:m: {:?}",
        record.controls
    );
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_proposes_a_charge_and_nothing_changes_until_a_person_applies_it() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("p5", "stn-p5");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_run_lost_after = 0\n", true),
        "",
    );
    let m_key = charges::run_key(&ChargeScope::M);
    let (acts, target) = (m_key.clone(), format!("station:{station}"));
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "stuck" && event["detail"]["condition"] == "run-lost" {
            call(
                tools,
                &acts,
                "propose_charge",
                json!({"charge": target, "agent": "M", "reason": "its Agent cannot start here"}),
            );
        }
    });
    seed_dark(&state, &names_of(tag), "p5-a");
    headquarters_until(&state, "M proposes", || {
        !answered(&m_key, "propose_charge").is_empty()
    })
    .await;
    let answer = answered(&m_key, "propose_charge").remove(0);
    assert!(answer.contains("\"filed\":true"), "{answer}");
    let filed = state
        .intake
        .reports(&ReportFilter::all().in_scope(ReportScope::M))
        .unwrap();
    let proposal = filed
        .iter()
        .find(|report| report.kind == "charge-proposal")
        .expect("a charge-proposal Report");
    assert!(
        proposal.text.contains("\"agent\":\"M\""),
        "{}",
        proposal.text
    );
    assert!(proposal.text.contains(&format!("station:{station}")));
    // Nothing was written: the roster still names the Agent it did.
    assert_eq!(
        state.roster.charges()[&format!("station:{station}")]
            .settings
            .agent,
        format!("s{tag}")
    );
    assert_eq!(audits(&state, "charge.proposed"), 1);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_station_charge_has_neither_restart_nor_propose() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("p6", "stn-p6");
    let state = kit(root.path(), tag, station, ("", true), "");
    let own = ChargeScope::Station(station.to_owned());
    let agent = format!("s{tag}");
    let (restart, propose) = off_the_workers({
        let desk = desk(&state, own, &agent);
        move || (desk.restart("m", "x"), desk.propose("m", "M", "x", None))
    })
    .await;
    assert!(restart.is_err(), "{restart:?}");
    assert!(propose.unwrap_err().contains("only M's charge"));
    // And its tools do not list them.
    let st_key = station_key(station);
    acting(st_key.clone(), |_, _| {});
    charges::tend(&state, false, true).await;
    super::station::wake(&state, &format!("station:{station}"), "look");
    tend_until(&state, "the Station's charge looks", || {
        super::station::TOOL_NAMES
            .lock()
            .unwrap()
            .contains_key(&st_key)
    })
    .await;
    let names = tool_names(&st_key);
    for tool in ["restart_charge", "propose_charge"] {
        assert!(!names.contains(&tool.to_owned()), "{tool} in {names:?}");
    }
    assert!(names.contains(&"wake_charge".to_owned()));
    charges::close_all(&state).await;
}

/// A turn woken for a Mission waiting to be verified whose harness tool calls all failed names the
/// failure: what the first call said, not "none of its tools answering a call".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_whose_tool_calls_all_failed_names_the_spawn_error() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("q1", "stn-q1");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_verifying_after = 0\nfailing_after = 1\n", true),
        "",
    );
    let m_key = charges::run_key(&ChargeScope::M);
    listen(&m_key);
    let spawn = "exec: failed to spawn code-mode host /x/codex-code-mode-host: No such file or \
                 directory (os error 2)";
    TOOL_ERRORS
        .lock()
        .unwrap()
        .insert(m_key.clone(), spawn.to_owned());
    seed(&state, "NOCH", "elsewhere", "v-q1", "verifying");
    // The Station says it degraded just before the record is written: both are waited for.
    headquarters_until(&state, "M's turn fails naming its tools", || {
        !charge_degradations(&state).is_empty()
            && state
                .intake
                .charge("m")
                .unwrap()
                .is_some_and(|record| record.failing.is_some())
    })
    .await;
    let found = charge_degradations(&state);
    let reason = &found[0].reason;
    assert!(
        reason.contains("failed to spawn code-mode host /x/codex-code-mode-host")
            && !reason.contains("none of its tools answering a call"),
        "{reason}"
    );
    // The retry turn that follows still carries the Mission's verifying event, so it is unacted again:
    // the charge stays degraded and its count does not fall.
    TOOL_ERRORS.lock().unwrap().remove(&m_key);
    let kept = state.intake.charge("m").unwrap().unwrap();
    assert!(
        kept.failing
            .as_ref()
            .is_some_and(|failing| failing.tools_unanswered)
    );
    let before = kept.failed_turns;
    state.charges.end_wait_of("m");
    let turns_of_m = |state: &DaemonState| {
        state.intake.charge("m").unwrap().map_or(0, |record| {
            record
                .logbook
                .iter()
                .filter(|entry| entry.kind == "turn")
                .count()
        })
    };
    let first = turns_of_m(&state);
    headquarters_until(&state, "M's retry turn", || turns_of_m(&state) > first).await;
    assert!(state.intake.charge("m").unwrap().unwrap().failed_turns >= before);
    assert!(!charge_degradations(&state).is_empty());
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charges_cancel_past_an_unreadable_run_names_it() {
    let root = tempfile::tempdir().unwrap();
    let tag = "n49";
    let state = station(root.path(), tag, "test", "", "");
    charges::tend(&state, false, true).await;
    let operation = names_of(tag);
    let own = desk(
        &state,
        ChargeScope::Operation(operation.clone()),
        &format!("k{tag}"),
    );
    // A Mission another Station holds, whose Run record nothing can read.
    let brief: crate::directorates::registry::store::Brief = serde_json::from_value(json!({
        "title": "work", "id": "n49-wedged", "source": "test", "operation": operation,
    }))
    .unwrap();
    state.intake.submit_brief(&brief).unwrap();
    let key = brief.key();
    let meta = crate::LeaseMeta {
        mission_id: Some(key.clone()),
        operation: Some(operation.clone()),
        ..crate::LeaseMeta::default()
    };
    state
        .intake
        .claim_with_lease(Some(&key), "elsewhere", Duration::from_secs(600), meta)
        .unwrap()
        .expect("the brief is claimed");
    let runs = root.path().join("registry/runs");
    std::fs::create_dir_all(&runs).unwrap();
    let record = runs.join("record-n49.json");
    std::fs::write(&record, "{\"number\": \"secret-value\"").unwrap();

    let answer = own.cancel(&key, "it is wedged").await.unwrap();
    let said: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(said["cancel_asked"], true, "{answer}");
    let passed = said["passed_over"].as_array().unwrap();
    assert_eq!(passed.len(), 1, "{answer}");
    assert_eq!(passed[0]["family"], "Run record", "{answer}");
    assert_eq!(passed[0]["key"], "record-n49", "{answer}");
    assert!(passed[0]["position"].as_str().is_some(), "{answer}");
    assert!(!answer.contains("secret-value"), "never a value: {answer}");
    assert_eq!(
        std::fs::read_to_string(&record).unwrap(),
        "{\"number\": \"secret-value\"",
        "the record stays stored unchanged"
    );
    charges::close_all(&state).await;
}

/// What the first failed tool call said is kept to `[charges] tool_error_bytes`, and says how much
/// was left out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_tool_calls_words_are_cut_to_the_setting() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("q9", "stn-q9");
    let mut state = kit(
        root.path(),
        tag,
        station,
        ("stuck_verifying_after = 0\nfailing_after = 1\n", true),
        "",
    );
    let mut limits = state.station.limits().clone();
    limits.charges.tool_error_bytes = crate::Limit::at(20);
    state.station = state.station.clone().into_builder().limits(limits).build();
    let m_key = charges::run_key(&ChargeScope::M);
    listen(&m_key);
    let spawn = "exec: failed to spawn the code-mode host: No such file or directory";
    TOOL_ERRORS
        .lock()
        .unwrap()
        .insert(m_key.clone(), spawn.to_owned());
    seed(&state, "NOCH", "elsewhere", "v-q9", "verifying");
    headquarters_until(&state, "M's turn fails naming its tools", || {
        !charge_degradations(&state).is_empty()
    })
    .await;
    TOOL_ERRORS.lock().unwrap().remove(&m_key);
    let cut = format!("{}… ({} more bytes)", &spawn[..20], spawn.len() - 20);
    let reason = &charge_degradations(&state)[0].reason;
    assert!(reason.contains(&cut), "{reason}");
    charges::close_all(&state).await;
}

/// Station `name` with a certificate that names no prompt key though it holds one, and M's key when
/// `m` is given.
fn certified_vault(
    state: &DaemonState,
    root: &crate::directorates::q::sealing::SigningKey,
    name: &str,
    m: Option<crate::directorates::q::sealing::Signer>,
) -> std::sync::Arc<crate::directorates::q::sealing::Vault> {
    use crate::directorates::q::sealing::{
        Certificate, PromptKey, SealingKey, SigningKey, StationCertificate, StationIdentity, Trust,
        Vault, publish_station_certificate,
    };
    use std::sync::Arc;
    let key = Arc::new(SealingKey::generate());
    let answers = Arc::new(SigningKey::generate());
    let now = unix_now();
    let held = StationCertificate {
        certificate: Certificate::issue_station(
            root,
            name,
            &key.public_key().to_text(),
            &answers.public_key(),
            m.is_some(),
            1,
            (now - 100.0, now + 86_400.0 * 30.0),
        ),
        issuer: None,
    };
    publish_station_certificate(state.intake.as_ref(), &held, name, now).unwrap();
    state.intake.check_in(name, Default::default()).unwrap();
    let vault = Vault::builder(state.intake.clone(), name, key)
        .trust(
            Trust::builder(vec![root.public_key()])
                .revocation_refresh(0.0)
                .build(),
        )
        .identity(StationIdentity::new(answers, None).prompt(Arc::new(PromptKey::generate())));
    Arc::new(match m {
        Some(signer) => vault.signer(signer).build(),
        None => vault.build(),
    })
}

/// M's key, certified by `root` for a while to certify Stations.
fn m_signer(
    root: &crate::directorates::q::sealing::SigningKey,
) -> crate::directorates::q::sealing::Signer {
    use crate::directorates::q::sealing::{Certificate, Purpose, Signer, SigningKey};
    let key = std::sync::Arc::new(SigningKey::generate());
    let now = unix_now();
    let certificate = Certificate::issue(
        root,
        "m",
        &key.public_key(),
        [Purpose::StationSealing].into_iter().collect(),
        1,
        (now - 100.0, now + 86_400.0 * 90.0),
    );
    Signer::builder(key, certificate).term(|| Some(1)).build()
}

fn renewals(state: &DaemonState) -> Vec<(Option<String>, String)> {
    let audited = state.intake.audit_records().unwrap();
    audited
        .into_iter()
        .filter(|entry| entry.action == "station.certificate.renewed")
        .map(|entry| (entry.resource, entry.target))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_station_with_m_s_key_renews_itself_and_those_the_charges_ask_for() {
    use crate::directorates::q::sealing::{SigningKey, station_certificate};
    use crate::station::server::logins::{LoginDesk, renew_certificates};
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, own) = ("rc1", "stn-rc1");
    let mut state = kit(root.path(), tag, own, ("", true), "");
    let authority = SigningKey::generate();
    let vault = certified_vault(&state, &authority, own, Some(m_signer(&authority)));
    state.station.credentials.accounts.logins = LoginDesk::builder().vault(vault).build();
    certified_vault(&state, &authority, "edge", None);
    let serial = |name: &str| {
        let held = station_certificate(state.intake.as_ref(), name).unwrap();
        held.unwrap().certificate.serial
    };

    // Its own, by itself, with one audit entry however often it looks.
    renew_certificates(&state);
    renew_certificates(&state);
    assert_eq!((serial(own), serial("edge")), (2, 1));
    let audited = renewals(&state);
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(audited[0].0, Some(format!("station:{own}")));
    let logins = &state.station.credentials.accounts.logins;
    assert_eq!(logins.certificate(), Default::default());

    listen(&charges::run_key(&ChargeScope::M));
    listen(&station_key(own));
    headquarters_until(&state, "both charges are kept", || {
        ["m".to_owned(), format!("station:{own}")]
            .iter()
            .all(|scope| {
                let kept = state.intake.charge(scope).unwrap();
                kept.is_some_and(|record| record.station == own)
            })
    })
    .await;
    // A Station's charge asks for its own Station, M's for any it names.
    let ask = |scope: ChargeScope, agent: &str, station: Option<&'static str>| {
        let desk = desk(&state, scope, agent);
        off_the_workers(move || desk.renew_certificate(station, "it asks no person"))
    };
    let stations = ChargeScope::Station(own.to_owned());
    let refused = ask(stations.clone(), "src1", Some("edge")).await;
    assert_eq!(refused.unwrap_err(), "that is not your Station");
    ask(stations, "src1", None).await.unwrap();
    let unnamed = ask(ChargeScope::M, "m-rc1", None).await;
    assert_eq!(unnamed.unwrap_err(), "name the Station");
    let unknown = ask(ChargeScope::M, "m-rc1", Some("nobody")).await;
    assert!(unknown.unwrap_err().contains("no such Station"));
    ask(ChargeScope::M, "m-rc1", Some("edge")).await.unwrap();
    renew_certificates(&state);
    assert_eq!((serial(own), serial("edge")), (3, 2));
    let audited = renewals(&state);
    assert!(
        audited.iter().any(
            |(resource, target)| resource.as_deref() == Some("station:edge")
                && target.contains("asked by charge:m")
        ),
        "{audited:?}"
    );
    charges::close_all(&state).await;
}

#[test]
fn a_station_told_not_to_renew_itself_leaves_it_to_its_charge() {
    use crate::directorates::q::sealing::SigningKey;
    use crate::station::server::logins::{LoginDesk, renew_certificates};
    let root = tempfile::tempdir().unwrap();
    let mut state = station(root.path(), "rc2", "test", "", "");
    let mut limits = state.station.limits().clone();
    limits.scheduler.renew_certificate_before = crate::bounds::Seconds::new(0);
    state.station = state.station.clone().into_builder().limits(limits).build();
    let authority = SigningKey::generate();
    let signer = m_signer(&authority);
    let vault = certified_vault(&state, &authority, &state.station_id, Some(signer));
    state.station.credentials.accounts.logins = LoginDesk::builder().vault(vault).build();
    renew_certificates(&state);
    assert!(renewals(&state).is_empty());
    let standing = state.station.credentials.accounts.logins.certificate();
    assert_eq!(standing.due.map(|due| due.serial), Some(1), "still told");
}
