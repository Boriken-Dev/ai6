//! A claimed Mission the Station cannot start yet says which step holds it.

use super::schedule_queued_once;
use super::tests::test_state;
use crate::directorates::m::mission::MissionState;
use crate::directorates::registry::store::StationSettings;

#[tokio::test(flavor = "multi_thread")]
async fn a_claimed_mission_without_a_run_has_a_waiting_reason() {
    let root = tempfile::tempdir().unwrap();
    let state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-agent\"\n");
    // The Station takes one Mission at a time, and another already holds its place.
    state
        .intake
        .set_station_settings("test", &StationSettings::try_new("test", 1).unwrap())
        .unwrap();
    state.starting.lock().unwrap().insert("another".to_owned());

    schedule_queued_once(&state).await;

    for id in ["mission-1", "mission-2"] {
        let mission = state.missions.lock().unwrap().get(id).unwrap().clone();
        assert_eq!(mission.state, MissionState::Queued, "{id} has no Run yet");
        let reason = mission
            .waiting
            .unwrap_or_else(|| panic!("{id} is queued with no reason said"));
        assert!(
            reason.starts_with("waiting for a place to start")
                && reason.contains("Mission capacity is full"),
            "{id}: {reason}"
        );
    }
}
