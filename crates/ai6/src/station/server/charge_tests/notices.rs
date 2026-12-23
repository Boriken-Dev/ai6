//! A charge's own notice settles: one filed with no condition in a turn a dark Station woke is
//! tied to that Station and closes when it checks in, and a charge whose only open item is a
//! notice it filed is woken by its timer, with the notice's ID, to settle it.

use serde_json::{Value, json};

use super::station::{M_CHARGE, acting, answered, call, forget_answers, headquarters_until, heard};
use super::*;
use crate::bounds::Seconds;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::reports::ReportFiling;
use crate::directorates::registry::limits::RegistryLimits;
use crate::directorates::registry::reports::{
    ReportCondition, ReportFiler, ReportFilter, ReportScope, ReportState,
};
use crate::directorates::registry::store::{AuditRecord, FileRegistry};
use crate::station::server::charges::conditions;
use crate::station::server::charges::notice::{self, Notice};

/// A Station `station` with M's charge kept by Agent `mTAG`, whose own table is `m_settings`.
fn m_station(root: &Path, tag: &str, station: &str, m_settings: &str) -> DaemonState {
    let charge_agent = |id: String| {
        format!(
            "[agent.{id}]\nhandler = \"mock-charge\"\nclearance = \"00\"\n\
             [agent.{id}.env]\nMOCK_CHARGE = \"1\"\n"
        )
    };
    let agents = format!(
        "{}{}[agent.M]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n",
        charge_agent(format!("s{tag}")),
        charge_agent(format!("m{tag}")),
    );
    let settings = format!(
        "\n[charge.\"station:{station}\"]\nagent = \"s{tag}\"\nwake_every = \"none\"\n\n\
         [charge.m]\nagent = \"m{tag}\"\n{m_settings}\n"
    );
    station_with(
        root,
        tag,
        station,
        &settings,
        "",
        &Extra {
            agents: &agents,
            ..Extra::default()
        },
    )
}

/// What a Station that checked in `after_ms` ago has gone: dark, to the Registry.
fn dark_after(state: &mut DaemonState, root: &Path, after_ms: u64) {
    let mut limits = RegistryLimits::default();
    limits.stations.gone_dark_after = Seconds(Duration::from_millis(after_ms));
    state.intake = Arc::new(
        FileRegistry::builder(root.join("registry"))
            .limits(limits)
            .build(),
    );
}

/// Files a notice of M's scope as M's charge would, with no condition.
fn file_notice(state: &DaemonState, tag: &str, title: &str) -> String {
    let filing = ReportFiling {
        title: title.to_owned(),
        text: format!("Text of {title}"),
        severity: Some("warning".to_owned()),
        kind: Some("charge-notice".to_owned()),
        ..ReportFiling::default()
    };
    let filer = ReportFiler::Charge {
        agent: format!("m{tag}"),
        scope: "m".to_owned(),
        run: "m".to_owned(),
    };
    notice::place(
        state,
        ReportScope::M,
        filer,
        Notice::new(filing, None, None).unwrap(),
        &|what, id| {
            state
                .intake
                .record_audit(&AuditRecord {
                    id: format!("test-{what}-{}", uuid::Uuid::new_v4()),
                    actor: "charge:m".to_owned(),
                    action: format!("charge.notice_{what}"),
                    operation: String::new(),
                    resource: Some("station:test".to_owned()),
                    target: id.to_owned(),
                    at: 1.0,
                })
                .map_err(|error| error.to_string())
        },
    )
    .unwrap()
    .id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notice_about_a_dark_station_with_no_condition_closes_when_the_station_checks_in() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n1", "stn-n1");
    let mut state = m_station(root.path(), tag, station, "wake_every = \"none\"\n");
    dark_after(&mut state, root.path(), 500);
    state
        .intake
        .check_in("worker", crate::wire::CheckIn::default())
        .unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;

    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let filing = m_key.clone();
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "health" && event["detail"]["flag"] == "station-dark" {
            // As M's Agent does: it names no condition.
            call(
                tools,
                &filing,
                "notify_person",
                json!({
                    "title": format!(
                        "Station {} is dark",
                        event["detail"]["station"].as_str().unwrap_or_default()
                    ),
                    "text": "It has not checked in. I could not reach it.",
                    "severity": "warning",
                }),
            );
        }
    });
    charges::tend(&state, true, true).await;
    headquarters_until(&state, "M files the notice", || {
        !answered(&m_key, "notify_person").is_empty()
    })
    .await;
    let filed = state
        .intake
        .reports(&ReportFilter::all().in_scope(ReportScope::M))
        .unwrap();
    assert_eq!(filed.len(), 1, "{filed:?}");
    let id = filed[0].id.clone();
    assert_eq!(
        filed[0].condition,
        Some(ReportCondition::StationDark {
            station: "worker".to_owned()
        }),
        "the Station takes the condition from the event that woke the turn"
    );

    // The Station checks in: the next pass closes the notice with the time and the reason.
    state
        .intake
        .check_in("worker", crate::wire::CheckIn::default())
        .unwrap();
    assert_eq!(conditions::sweep(&state), vec![id.clone()]);
    let closed = state.intake.report(&id).unwrap().unwrap();
    assert_eq!(closed.state, ReportState::Closed);
    let resolution = closed.resolution.expect("a resolution");
    assert_eq!(resolution.by, conditions::CLEARED_BY);
    assert!(resolution.note.unwrap().contains("checked in again"));
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
    charges::close_all(&state).await;
}

/// Two Stations are dark and the notice names neither: it is tied to no condition, so nothing closes
/// it when they check in, and the charge settles it when its timer lists it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notice_that_names_neither_of_two_dark_stations_is_settled_through_the_timer() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n4", "stn-n4");
    let mut state = m_station(root.path(), tag, station, "wake_every = 1\n");
    dark_after(&mut state, root.path(), 500);
    let check_in = |state: &DaemonState| {
        for name in ["worker", "edge"] {
            state
                .intake
                .check_in(name, crate::wire::CheckIn::default())
                .unwrap();
        }
    };
    check_in(&state);
    tokio::time::sleep(Duration::from_millis(700)).await;

    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let back = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (acts_as, returned) = (m_key.clone(), back.clone());
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "health" && event["detail"]["flag"] == "station-dark" {
            call(
                tools,
                &acts_as,
                "notify_person",
                json!({
                    "title": "Two Stations went dark at once",
                    "text": "They may share a network. I could not reach either.",
                    "severity": "warning",
                }),
            );
        }
        if event["kind"] == "timer" && returned.load(std::sync::atomic::Ordering::Acquire) {
            let listed = event["detail"]["area"]["notices_to_settle"]["notices"].as_array();
            for notice in listed.into_iter().flatten() {
                call(
                    tools,
                    &acts_as,
                    "assess_report",
                    json!({
                        "report": notice["id"],
                        "assessment": "no_action",
                        "reason": "Both check in again.",
                    }),
                );
            }
        }
    });
    charges::tend(&state, true, true).await;
    headquarters_until(&state, "M files the notice", || {
        answered(&m_key, "notify_person").len() >= 2
    })
    .await;
    let filed = state
        .intake
        .reports(&ReportFilter::all().in_scope(ReportScope::M))
        .unwrap();
    assert_eq!(filed.len(), 1, "one subject, one Report: {filed:?}");
    assert_eq!(filed[0].condition, None, "neither Station is a guess");
    let id = filed[0].id.clone();

    // Both are back: no condition clears it, and the timer brings it to the charge.
    let mut limits = RegistryLimits::default();
    limits.stations.gone_dark_after = Seconds(Duration::from_secs(3_600));
    state.intake = Arc::new(
        FileRegistry::builder(root.path().join("registry"))
            .limits(limits)
            .build(),
    );
    check_in(&state);
    assert_eq!(conditions::sweep(&state), Vec::<String>::new());
    assert_eq!(
        state.intake.report(&id).unwrap().unwrap().state,
        ReportState::Open
    );
    back.store(true, std::sync::atomic::Ordering::Release);
    headquarters_until(&state, "the charge settles the notice", || {
        state.intake.report(&id).unwrap().unwrap().state == ReportState::Closed
    })
    .await;
    let settled = state.intake.report(&id).unwrap().unwrap();
    assert_eq!(settled.assessment.unwrap().by, "charge:m");
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_with_only_its_own_notice_open_is_woken_by_its_timer_with_the_notice_s_id() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n2", "stn-n2");
    let state = m_station(root.path(), tag, station, "wake_every = 1\n");
    let id = file_notice(&state, tag, "Disk fell on the build host");
    let m_key = charges::run_key(&ChargeScope::M);
    let before = heard(&m_key, "timer").len();
    acting(m_key.clone(), |_, _| {});

    charges::tend(&state, true, true).await;
    headquarters_until(&state, "the timer wakes M for its notice", || {
        heard(&m_key, "timer").len() > before
    })
    .await;
    let timer = heard(&m_key, "timer").pop().unwrap();
    let listed: Vec<&Value> = timer["area"]["notices_to_settle"]["notices"]
        .as_array()
        .expect("the timer names the notices to settle")
        .iter()
        .collect();
    assert_eq!(listed.len(), 1, "{timer}");
    assert_eq!(listed[0]["id"], id.as_str());
    // It is no backlog: the count the health summary reports leaves it out.
    assert_eq!(timer["area"]["reports_unassessed"], 0, "{timer}");
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_that_leaves_its_notice_open_files_no_other_over_several_timer_wakes() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n3", "stn-n3");
    let state = m_station(root.path(), tag, station, "wake_every = 1\n");
    let id = file_notice(&state, tag, "Disk fell on the build host");
    let m_key = charges::run_key(&ChargeScope::M);
    let before = heard(&m_key, "timer").len();
    forget_answers(&m_key);
    // It looks at the notice each wake and, as an Agent that reports again does, says it once
    // more under the same words: that is the notice it holds, updated, never a second.
    let again = m_key.clone();
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "timer" {
            call(
                tools,
                &again,
                "notify_person",
                json!({
                    "title": "Disk fell on the build host",
                    "text": "Still low; nobody has acted.",
                    "severity": "warning",
                }),
            );
        }
    });
    let began = Instant::now();
    charges::tend(&state, true, true).await;
    headquarters_until(&state, "three timer wakes", || {
        heard(&m_key, "timer").len() >= before + 3
    })
    .await;
    let spent = began.elapsed().as_secs_f64();
    let woken = heard(&m_key, "timer").len() - before;
    // It is never woken more often than `wake_every` because of its own notice.
    assert!(woken as f64 <= spent + 1.0, "{woken} wakes in {spent}s");
    let held = state
        .intake
        .reports(&ReportFilter::all().in_scope(ReportScope::M))
        .unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].id, id);
    assert_eq!(held[0].state, ReportState::Open);
    assert!(held[0].occurrences >= 2, "{}", held[0].occurrences);
    assert_eq!(
        crate::station::server::charges::area::unassessed(&state, &ChargeScope::M),
        0
    );
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
    charges::close_all(&state).await;
}

/// Both Stations are dark and M's Agent files one notice that names both, in the turn they woke:
/// the notice is tied to each. Returns the Station, the notice's ID and M's Run name.
async fn one_notice_about_two_dark_stations(
    root: &Path,
    tag: &str,
    station: &str,
) -> (DaemonState, String, String) {
    let mut state = m_station(root, tag, station, "wake_every = \"none\"\n");
    dark_after(&mut state, root, 500);
    for name in ["worker", "edge"] {
        state
            .intake
            .check_in(name, crate::wire::CheckIn::default())
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let filing = m_key.clone();
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "health" && event["detail"]["flag"] == "station-dark" {
            call(
                tools,
                &filing,
                "notify_person",
                json!({
                    "title": "Stations worker and edge are dark",
                    "text": "Neither has checked in. I could not reach either.",
                    "severity": "warning",
                }),
            );
        }
    });
    charges::tend(&state, true, true).await;
    headquarters_until(&state, "M files the notice", || {
        answered(&m_key, "notify_person").len() >= 2
    })
    .await;
    let filed = state
        .intake
        .reports(&ReportFilter::all().in_scope(ReportScope::M))
        .unwrap();
    assert_eq!(filed.len(), 1, "one subject, one Report: {filed:?}");
    let tied: std::collections::BTreeSet<String> =
        filed[0].conditions().map(ToString::to_string).collect();
    assert_eq!(
        tied.into_iter().collect::<Vec<_>>(),
        ["station-dark:edge", "station-dark:worker"],
        "the notice names both, and the turn was woken by both"
    );
    let id = filed[0].id.clone();
    (state, id, m_key)
}

async fn stop(state: &DaemonState) {
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
    charges::close_all(state).await;
}

/// M files one notice about two Stations that are dark. It is tied to both, so when both are back
/// it closes by itself, and its resolution says when each cleared.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notice_about_two_dark_stations_closes_when_both_are_back() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (state, id, _) = one_notice_about_two_dark_stations(root.path(), "n5", "stn-n5").await;

    let check_in = |name: &str| {
        state
            .intake
            .check_in(name, crate::wire::CheckIn::default())
            .unwrap();
    };
    check_in("worker");
    assert!(conditions::sweep(&state).is_empty(), "edge is still dark");
    check_in("worker");
    check_in("edge");
    assert_eq!(conditions::sweep(&state), vec![id.clone()]);
    let closed = state.intake.report(&id).unwrap().unwrap();
    assert_eq!(closed.state, ReportState::Closed);
    let resolution = closed.resolution.clone().expect("a resolution");
    assert_eq!(resolution.by, conditions::CLEARED_BY);
    let note = resolution.note.unwrap();
    for named in ["station-dark:worker cleared", "station-dark:edge cleared"] {
        assert!(note.contains(named), "{note}");
    }
    assert!(note.contains("checked in again"), "{note}");
    assert_eq!(closed.cleared.len(), 2, "each says when it cleared");
    let cleared = state
        .intake
        .audit_records()
        .unwrap()
        .iter()
        .filter(|record| record.action == conditions::CLEARED_ACTION)
        .count();
    assert_eq!(cleared, 2, "each clearing is audited");
    stop(&state).await;
}

/// One of the two is back and the other is dark: the notice stays open, every surface says which
/// still stands, and one that goes dark again is taken back among them, not filed anew.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_stays_open_while_one_is_still_dark_and_says_which() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (state, id, m_key) = one_notice_about_two_dark_stations(root.path(), "n6", "stn-n6").await;

    state
        .intake
        .check_in("worker", crate::wire::CheckIn::default())
        .unwrap();
    assert!(conditions::sweep(&state).is_empty());
    let held = state.intake.report(&id).unwrap().unwrap();
    assert_eq!(held.state, ReportState::Open);
    let standing: Vec<String> = held
        .standing_conditions()
        .into_iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(standing, ["station-dark:edge"]);
    assert_eq!(held.cleared.len(), 1);
    assert_eq!(held.cleared[0].condition.to_string(), "station-dark:worker");

    // The tool a charge lists its Reports with says which still stand.
    let desk = crate::station::server::charges::keep::AreaDesk::new(
        state.clone(),
        ChargeScope::M,
        m_key.clone(),
    );
    let listed: String = desk.open_reports().unwrap().split_whitespace().collect();
    for (condition, standing) in [("edge", true), ("worker", false)] {
        let row = format!(r#""condition":"station-dark:{condition}","standing":{standing}"#);
        assert!(listed.contains(&row), "{row}: {listed}");
    }

    // The Station that was back goes dark again before the other returns: it stands again.
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(conditions::sweep(&state).is_empty());
    let both = state.intake.report(&id).unwrap().unwrap();
    assert_eq!(both.standing_conditions().len(), 2, "{both:?}");
    assert!(both.cleared.is_empty());
    assert_eq!(
        state
            .intake
            .audit_records()
            .unwrap()
            .iter()
            .filter(|record| record.action == conditions::BACK_ACTION)
            .count(),
        1
    );
    stop(&state).await;
}

/// A notice that names a Station but was filed outside any wake is tied to nothing, so only what
/// the timer event says can settle it. The stand-in judges by that alone: it closes a notice only
/// when the event shows every Station it names alive, whatever it was told before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_timer_event_says_that_a_named_station_is_back() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n7", "stn-n7");
    let mut state = m_station(root.path(), tag, station, "wake_every = 1\n");
    dark_after(&mut state, root.path(), 500);
    state
        .intake
        .check_in("worker", crate::wire::CheckIn::default())
        .unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    let id = file_notice(&state, tag, "Station worker has not checked in");

    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let before = heard(&m_key, "timer").len();
    let acts_as = m_key.clone();
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] != "timer" {
            // A health event no tool was called for waits for the next wake.
            call(tools, &acts_as, "open_reports", json!({}));
            return;
        }
        let listed = event["detail"]["area"]["notices_to_settle"]["notices"].as_array();
        for notice in listed.into_iter().flatten() {
            let named = notice["about"]["stations"].as_array();
            let back = named.is_some_and(|stations| {
                !stations.is_empty() && stations.iter().all(|each| each["state"] == "alive")
            });
            if back {
                call(
                    tools,
                    &acts_as,
                    "assess_report",
                    json!({
                        "report": notice["id"],
                        "assessment": "no_action",
                        "reason": "The event shows worker checking in again.",
                    }),
                );
            }
        }
    });
    charges::tend(&state, true, true).await;
    headquarters_until(&state, "a timer turn is told worker is dark", || {
        heard(&m_key, "timer").len() > before
    })
    .await;
    let told = heard(&m_key, "timer").pop().unwrap();
    let about = &told["area"]["notices_to_settle"]["notices"][0]["about"];
    assert_eq!(about["stations"][0]["station"], "worker", "{told}");
    assert_eq!(about["stations"][0]["state"], "dark", "{told}");
    assert!(about["stations"][0]["last_check_in"].as_f64().is_some());
    assert_eq!(
        state.intake.report(&id).unwrap().unwrap().state,
        ReportState::Open,
        "worker is dark: nothing to close"
    );

    // The Station checks in; the next timer event says so, and the stand-in settles on it.
    headquarters_until(&state, "the charge settles the notice", || {
        state
            .intake
            .check_in("worker", crate::wire::CheckIn::default())
            .unwrap();
        state.intake.report(&id).unwrap().unwrap().state == ReportState::Closed
    })
    .await;
    let settled = state.intake.report(&id).unwrap().unwrap();
    assert_eq!(settled.assessment.unwrap().by, "charge:m");
    stop(&state).await;
}

/// A timer turn that finds the charge's own notices as they were at the last one waits twice as
/// long for the next, up to `wake_backoff_max`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_timer_turn_that_changes_nothing_waits_longer_next_time() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n8", "stn-n8");
    let state = m_station(
        root.path(),
        tag,
        station,
        "wake_every = 1\nwake_backoff_max = 8\n",
    );
    file_notice(&state, tag, "Disk fell on the build host");
    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let turns: Arc<std::sync::Mutex<Vec<Instant>>> = Arc::default();
    let seen = turns.clone();
    acting(m_key.clone(), move |_, event| {
        if event["kind"] == "timer" {
            seen.lock().unwrap().push(Instant::now());
        }
    });
    charges::tend(&state, true, true).await;
    headquarters_until(&state, "four timer turns", || {
        turns.lock().unwrap().len() >= 4
    })
    .await;
    let at = turns.lock().unwrap().clone();
    let gaps: Vec<f64> = at
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).as_secs_f64())
        .collect();
    let (first, last) = (gaps[0], gaps[gaps.len() - 1]);
    assert!(
        last >= first * 1.8 && last >= 1.8,
        "the wait after unchanged turns grows: {gaps:?}"
    );
    assert!(
        gaps.windows(2).all(|pair| pair[1] + 0.3 >= pair[0]),
        "and never shrinks while nothing changes: {gaps:?}"
    );
    stop(&state).await;
}

/// Records when each timer turn of M's charge begins, and settles nothing.
fn timing_timer_turns(m_key: &str) -> Arc<std::sync::Mutex<Vec<Instant>>> {
    let turns: Arc<std::sync::Mutex<Vec<Instant>>> = Arc::default();
    let (seen, acts_as) = (turns.clone(), m_key.to_owned());
    acting(m_key.to_owned(), move |tools, event| {
        if event["kind"] == "timer" {
            seen.lock().unwrap().push(Instant::now());
        } else {
            // A health event no tool was called for waits for the next wake.
            call(tools, &acts_as, "open_reports", json!({}));
        }
    });
    turns
}

/// How long M's charge waits for its next timer turn, by its record.
fn unchanged_turns(state: &DaemonState) -> u32 {
    let record = state.intake.charge("m").unwrap().unwrap();
    record.notices_unchanged.map_or(0, |found| found.turns)
}

/// The Station stops and starts again: the wait of an unchanged notice goes on from where it
/// stood, and does not begin at `wake_every` again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_goes_on_from_the_wait_an_unchanged_notice_stood_at() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n9", "stn-n9");
    let settings = "wake_every = 1\nwake_backoff_max = 60\n";
    let state = m_station(root.path(), tag, station, settings);
    file_notice(&state, tag, "Disk fell on the build host");
    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let turns = timing_timer_turns(&m_key);
    charges::tend(&state, true, true).await;
    headquarters_until(&state, "two unchanged turns", || {
        unchanged_turns(&state) >= 2
    })
    .await;
    let stood = turns.lock().unwrap().len();
    let last = turns.lock().unwrap()[stood - 1];
    stop(&state).await;

    let state = m_station(root.path(), tag, station, settings);
    charges::tend(&state, true, true).await;
    headquarters_until(&state, "the next timer turn", || {
        turns.lock().unwrap().len() > stood
    })
    .await;
    let waited = (turns.lock().unwrap()[stood] - last).as_secs_f64();
    assert!(waited >= 3.5, "four times `wake_every`, not one: {waited}");
    headquarters_until(&state, "it is counted on", || unchanged_turns(&state) >= 3).await;
    stop(&state).await;
    forget_calls(&m_key);
}

/// While the timer waits long for an unchanged notice, a person's wake, an event and other open
/// work are each taken as soon as they come.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_longer_wait_holds_back_nothing_but_the_timers_own_look() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n10", "stn-n10");
    let mut state = m_station(
        root.path(),
        tag,
        station,
        "wake_every = 1\nwake_backoff_max = 600\n",
    );
    dark_after(&mut state, root.path(), 3_000);
    file_notice(&state, tag, "Disk fell on the build host");
    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let turns = timing_timer_turns(&m_key);
    let soon = Duration::from_secs(5);
    charges::tend(&state, true, true).await;
    let long_wait = || unchanged_turns(&state) >= 3;
    headquarters_until(
        &state,
        "the next timer look is eight seconds off",
        long_wait,
    )
    .await;

    // A person's wake.
    let before = heard(&m_key, "control").len();
    let asked = Instant::now();
    state
        .intake
        .request_charge_wake("m", "person-1", "look now")
        .unwrap();
    headquarters_until(&state, "the person's wake is taken", || {
        heard(&m_key, "control").len() > before
    })
    .await;
    assert!(asked.elapsed() < soon, "{:?}", asked.elapsed());

    // An event: a Station goes dark.
    headquarters_until(&state, "the wait is long again", long_wait).await;
    let before = heard(&m_key, "health").len();
    state
        .intake
        .check_in("worker", crate::wire::CheckIn::default())
        .unwrap();
    let asked = Instant::now();
    headquarters_until(&state, "the dark Station is told", || {
        heard(&m_key, "health").len() > before
    })
    .await;
    assert!(asked.elapsed() < Duration::from_secs(3) + soon);

    // Other open work: the timer looks every `wake_every` again.
    headquarters_until(&state, "the wait is long once more", long_wait).await;
    state
        .intake
        .file_report(&crate::directorates::registry::reports::Report::new(
            "from-a-person",
            ReportScope::M,
            "finding",
            crate::directorates::registry::logbook::Severity::Warning,
            "The build is slow",
            "Since yesterday.",
            ReportFiler::Agent {
                agent: "007".to_owned(),
                run: "run-1".to_owned(),
                mission: "G-1".to_owned(),
            },
            1.0,
        ))
        .unwrap();
    let from = turns.lock().unwrap().len();
    let asked = Instant::now();
    headquarters_until(&state, "two timer looks at the open Report", || {
        turns.lock().unwrap().len() >= from + 2
    })
    .await;
    assert!(asked.elapsed() < soon * 2, "{:?}", asked.elapsed());
    stop(&state).await;
}

/// A notice an earlier build stored, tied to nothing, that names two Stations which have both
/// checked in since: the timer's event says that each is alive, and a charge that judges by the
/// event alone closes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_untied_notice_about_two_stations_that_are_back_is_settled_by_what_the_event_says()
{
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("n11", "stn-n11");
    let state = m_station(root.path(), tag, station, "wake_every = 1\n");
    for name in ["worker", "edge-two"] {
        state
            .intake
            .check_in(name, crate::wire::CheckIn::default())
            .unwrap();
    }
    let raw = r#"{"id":"report-older","scope":"m","kind":"charge-notice","severity":"warning","title":"Stations worker and edge-two are dark and unreachable","text":"Neither worker nor edge-two has checked in, and station_host_exec reaches neither.","filer":{"type":"charge","agent":"chief","scope":"m","run":"m"},"state":"open","created":10.0,"updated":10.0,"revision":1,"updated_by":"ai6","subject":"charge-notice|m|stations worker and edge-two are dark and unreachable"}"#;
    let older: crate::directorates::registry::reports::Report = serde_json::from_str(raw).unwrap();
    assert_eq!(older.conditions().count(), 0);
    state.intake.file_report(&older).unwrap();

    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let acts_as = m_key.clone();
    acting(m_key.clone(), move |tools, event| {
        let listed = event["detail"]["area"]["notices_to_settle"]["notices"].as_array();
        for notice in listed.into_iter().flatten() {
            let named = notice["about"]["stations"].as_array().unwrap();
            if named.len() == 2 && named.iter().all(|each| each["state"] == "alive") {
                call(
                    tools,
                    &acts_as,
                    "assess_report",
                    json!({
                        "report": notice["id"],
                        "assessment": "no_action",
                        "reason": "The event shows both checking in again.",
                    }),
                );
            }
        }
    });
    charges::tend(&state, true, true).await;
    headquarters_until(&state, "the older notice is settled", || {
        state.intake.report("report-older").unwrap().unwrap().state == ReportState::Closed
    })
    .await;
    stop(&state).await;
}
