//! A Station that is off is not reported dark, its charges' lapsed leases are not stuck charges, and
//! M does not heal it, until it is on; then everything is as it was.

use std::time::Duration;

use serde_json::json;

use super::station::{M_CHARGE, acting, call, headquarters_until, kit};
use super::*;
use crate::bounds::Seconds;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::registry::charges::ChargeLogEntry;
use crate::directorates::registry::limits::RegistryLimits;
use crate::directorates::registry::store::FileRegistry;

const MINUTE: Duration = Duration::from_secs(60);

/// M's charge told of a Station that checked in once and went quiet, then is off, then on: it is
/// told only while it is on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_is_not_told_a_station_is_dark_while_it_is_off() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let mut state = kit(root.path(), "s1", "stn-s1", ("", true), "");
    let mut registry = RegistryLimits::default();
    registry.stations.gone_dark_after = Seconds(Duration::from_millis(10));
    state.intake = Arc::new(
        FileRegistry::builder(root.path().join("registry-stopped"))
            .limits(registry)
            .build(),
    );
    state.intake.check_in("away", Default::default()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    state
        .intake
        .stop_station("away", None, "a new disk", "alice")
        .unwrap();
    let text = charges::wake_text(&state, "m").await;
    assert!(!text.contains("station-dark"), "{text}");
    assert!(!text.contains("away"), "{text}");

    // It is on and still silent: it is down.
    state.intake.resume_station("away").unwrap();
    let text = charges::wake_text(&state, "m").await;
    assert!(text.contains("station-dark"), "{text}");
    charges::close_all(&state).await;
}

/// M was told a Station is dark, and the Station is turned off and on without having checked in: M
/// is told once more, since it is down.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_is_told_again_when_a_silent_station_is_turned_off_and_on() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let mut state = kit(root.path(), "s5", "stn-s5", ("", true), "");
    let mut registry = RegistryLimits::default();
    registry.stations.gone_dark_after = Seconds(Duration::from_millis(10));
    state.intake = Arc::new(
        FileRegistry::builder(root.path().join("registry-again"))
            .limits(registry)
            .build(),
    );
    state.intake.check_in("away", Default::default()).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    // What M is told counts as told once its turn called a tool.
    let key = charges::run_key(&ChargeScope::M);
    let own = key.clone();
    acting(key, move |tools, _| {
        call(tools, &own, "reports", json!({}));
    });
    let knows = || {
        state
            .intake
            .charge("m")
            .unwrap()
            .is_some_and(|record| record.seen.iter().any(|key| key.starts_with("dark:away:")))
    };
    headquarters_until(&state, "M is told", knows).await;
    state
        .intake
        .stop_station("away", None, "a new disk", "alice")
        .unwrap();
    headquarters_until(&state, "M's charge forgets it", || !knows()).await;
    for _ in 0..5 {
        charges::tend(&state, true, true).await;
    }
    assert!(!knows(), "it is off");
    state.intake.resume_station("away").unwrap();
    headquarters_until(&state, "M is told again", knows).await;
    charges::close_all(&state).await;
}

/// What a Station that is off held is not a stuck charge until its mark ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_a_stopped_station_held_is_not_stuck_until_the_mark_ends() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("s2", "stn-s2");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_charge_after = 0\n", true),
        "",
    );
    state
        .intake
        .check_in("gone-station", Default::default())
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));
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
    let survey = |state: &DaemonState| {
        let m = state.roster.charges().get("m").cloned().unwrap();
        let looking = state.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                charges::area::survey(&looking, &m, &mut BTreeMap::new(), unix_now())
            })
            .await
            .unwrap()
            .stuck
            .into_iter()
            .filter(|stuck| stuck.condition == "charge-lapsed")
            .count()
        }
    };
    state
        .intake
        .stop_station("gone-station", Some(10 * MINUTE), "deploy", "alice")
        .unwrap();
    assert_eq!(survey(&state).await, 0, "the stop is not a fault");
    state.intake.resume_station("gone-station").unwrap();
    assert_eq!(survey(&state).await, 1, "as before once the mark ends");
    // A marked Station that checks in is running: its lapsed charge is no silence.
    state
        .intake
        .stop_station("gone-station", Some(10 * MINUTE), "deploy", "alice")
        .unwrap();
    assert_eq!(survey(&state).await, 0);
    state
        .intake
        .check_in("gone-station", Default::default())
        .unwrap();
    assert_eq!(survey(&state).await, 1, "a running Station hides nothing");
}

/// A charge that failed its turns is reported, whether or not its Station is marked: that is no
/// silence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failing_charge_of_a_marked_station_is_still_reported() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("s4", "stn-s4");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_charge_after = 0\nfailing_after = 1\n", true),
        "",
    );
    let held = state
        .intake
        .claim_charge(
            &scope(tag),
            &format!("k{tag}"),
            "marked",
            Duration::from_secs(600),
        )
        .unwrap();
    state
        .intake
        .update_charge(
            &scope(tag),
            "marked",
            held.fence,
            None,
            ChargeUpdate::default()
                .log(ChargeLogEntry::new("turn", "woke for a stuck event", 10.0))
                .log(ChargeLogEntry::new("unacted", "no tool answered", 10.0))
                .turn_ended(true),
        )
        .unwrap();
    state
        .intake
        .stop_station("marked", Some(10 * MINUTE), "deploy", "alice")
        .unwrap();
    let m = state.roster.charges().get("m").cloned().unwrap();
    let looking = state.clone();
    let stuck = tokio::task::spawn_blocking(move || {
        charges::area::survey(&looking, &m, &mut BTreeMap::new(), unix_now()).stuck
    })
    .await
    .unwrap();
    assert!(
        stuck
            .iter()
            .any(|stuck| stuck.condition == "charge-failing"),
        "{:?}",
        stuck
            .iter()
            .map(|stuck| stuck.condition)
            .collect::<Vec<_>>()
    );
}

/// M does not try to heal a Station that is off, and says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_does_not_heal_a_station_that_is_off() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let state = kit(root.path(), "s3", "stn-s3", ("", true), "");
    state.intake.check_in("quiet", Default::default()).unwrap();
    state
        .intake
        .stop_station("quiet", Some(10 * MINUTE), "disk swap", "alice")
        .unwrap();
    charges::tend(&state, true, true).await;
    let desk =
        crate::station::server::charges::keep::AreaDesk::new(state.clone(), ChargeScope::M, "ss3");
    let refused = desk.heal_station("quiet", "no check-in").unwrap_err();
    assert!(refused.contains("is off until "), "{refused}");
    assert!(refused.contains("alice: disk swap"), "{refused}");
    assert!(
        state
            .intake
            .list_audit_by_action("station.heal.begin", 10)
            .unwrap()
            .is_empty(),
        "a refused heal begins nothing"
    );
    charges::close_all(&state).await;
}
