//! A Station stopped on purpose is not reported dark, its charges' lapsed leases are not stuck
//! charges, and M does not heal it, until the mark ends; then everything is as it was.

use std::time::Duration;

use super::station::{M_CHARGE, kit};
use super::*;
use crate::bounds::Seconds;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::registry::charges::ChargeLogEntry;
use crate::directorates::registry::limits::RegistryLimits;
use crate::directorates::registry::store::FileRegistry;

const MINUTE: Duration = Duration::from_secs(60);

/// M's charge told of a Station that checked in once and went quiet, then marked stopped on
/// purpose, then not: it is told only while the mark does not hold.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_is_not_told_a_station_is_dark_while_it_is_stopped_on_purpose() {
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
        .stop_station("away", 10 * MINUTE, "deploy", "alice")
        .unwrap();
    let text = charges::wake_text(&state, "m").await;
    assert!(!text.contains("station-dark"), "{text}");
    assert!(!text.contains("away"), "{text}");

    // The mark ends: the silence is reported as it always was.
    state.intake.resume_station("away").unwrap();
    let text = charges::wake_text(&state, "m").await;
    assert!(text.contains("station-dark"), "{text}");
    charges::close_all(&state).await;
}

/// What a Station stopped on purpose held is not a stuck charge until its mark ends.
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
        .stop_station("gone-station", 10 * MINUTE, "deploy", "alice")
        .unwrap();
    assert_eq!(survey(&state).await, 0, "the stop is not a fault");
    state.intake.resume_station("gone-station").unwrap();
    assert_eq!(survey(&state).await, 1, "as before once the mark ends");
    // A marked Station that checks in is running: its lapsed charge is no silence.
    state
        .intake
        .stop_station("gone-station", 10 * MINUTE, "deploy", "alice")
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
        .stop_station("marked", 10 * MINUTE, "deploy", "alice")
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

/// M does not try to heal a Station that is stopped on purpose, and says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_does_not_heal_a_station_that_is_stopped_on_purpose() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let state = kit(root.path(), "s3", "stn-s3", ("", true), "");
    state.intake.check_in("quiet", Default::default()).unwrap();
    state
        .intake
        .stop_station("quiet", 10 * MINUTE, "disk swap", "alice")
        .unwrap();
    charges::tend(&state, true, true).await;
    let desk =
        crate::station::server::charges::keep::AreaDesk::new(state.clone(), ChargeScope::M, "ss3");
    let refused = desk.heal_station("quiet", "no check-in").unwrap_err();
    assert!(refused.contains("stopped on purpose"), "{refused}");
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
