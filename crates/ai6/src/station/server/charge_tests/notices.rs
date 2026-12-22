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
