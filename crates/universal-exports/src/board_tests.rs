//! The Mission board is built from the Registry's Run records, so a gateway that has just
//! started lists the Runs that ended or wait to be checked, with live frames laid over them.

use std::time::Duration;

use ai6::directorates::registry::backend::*;
use ai6::{NewRun, RunResult, RunStatus, RunUpdate};
use ai6_diptel::{LifecycleEvent, RunState};
use serde_json::Value;

use crate::controls::tests::{STATION_TOKEN, restarted, restarted_with, served};
use crate::{MissionId, OperationId, RunId};

async fn get(base: &str, token: &str, path: &str) -> reqwest::Response {
    reqwest::Client::new()
        .get(format!("{base}{path}"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
}

/// Records a Run of `mission` in `operation` held by `worker`, in `state`, closed when
/// `status` says so.
pub(crate) fn record(
    registry: &(impl RegistryBackend + ?Sized),
    mission: &str,
    operation: &str,
    state: &str,
    status: RunStatus,
) {
    let opened = registry
        .open_run(
            NewRun::builder(format!("record-{mission}"), mission, "worker")
                .operation(operation)
                .provider_id(format!("run-{mission}"))
                .build(),
            Duration::from_secs(60),
        )
        .unwrap();
    registry
        .update_run(
            &opened.id,
            "worker",
            opened.fence,
            RunUpdate::default()
                .result(RunResult::new(state))
                .status(status),
        )
        .unwrap();
}

/// What the Registry holds after the gateway that served is gone: it no longer says it is up.
fn forget_gateways(registry: &impl RegistryBackend) {
    registry
        .factor_retain("gateway-presence", &mut |_, _| false)
        .unwrap();
}

fn states<'a>(missions: &'a Value, mission: &str) -> Vec<&'a str> {
    missions
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["mission_id"] == mission)
        .flat_map(|entry| entry["runs"].as_array().unwrap())
        .map(|run| run["state"].as_str().unwrap_or("none"))
        .collect()
}

#[tokio::test]
async fn historical_run_lookup_reads_records_and_checks_mission_read() {
    let served = served().await;
    record(&served.registry, "m-ended", "G", "done", RunStatus::Ended);
    record(&served.registry, "m-other", "L", "done", RunStatus::Ended);
    for id in ["record-m-ended", "run-m-ended"] {
        let response = get(&served.base, &served.viewer, &format!("/v1/runs/{id}")).await;
        assert_eq!(response.status(), 200);
        let run: Value = response.json().await.unwrap();
        assert_eq!(run["mission_id"], "m-ended");
        assert_eq!(run["state"], "done");
    }
    let hidden = get(&served.base, &served.viewer, "/v1/runs/record-m-other").await;
    assert_eq!(hidden.status(), 404);
}

#[tokio::test]
async fn a_restarted_gateway_lists_ended_verifying_and_live_runs_from_the_registry() {
    let served = served().await;
    record(&served.registry, "m-ended", "G", "done", RunStatus::Ended);
    record(
        &served.registry,
        "m-verifying",
        "G",
        "verifying",
        RunStatus::Active,
    );
    record(&served.registry, "m-other", "L", "done", RunStatus::Ended);
    forget_gateways(&served.registry);
    let again = restarted(&served).await;

    let listed = get(&again.base, &served.viewer, "/v1/missions").await;
    assert_eq!(listed.status(), 200);
    let missions: Value = listed.json().await.unwrap();

    assert_eq!(states(&missions, "m-ended"), ["done"]);
    assert_eq!(states(&missions, "m-verifying"), ["verifying"]);
    // Recorded as running with no result yet, and no frame received since the restart.
    assert_eq!(states(&missions, "mission-g"), ["none"]);
    let ended = &missions
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["mission_id"] == "m-ended")
        .unwrap()["runs"][0];
    assert_eq!(ended["station_id"], "worker");
    assert_eq!(ended["run_id"], "run-m-ended");
    // Another Operation's Run is not the viewer's to see, recorded or not.
    assert!(states(&missions, "m-other").is_empty());
    assert!(states(&missions, "mission-l").is_empty());

    let board: Value = get(&again.base, &served.viewer, "/v1/board")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(board.as_array().unwrap().len(), 3);

    // The Mission's own route finds it.
    let detail = get(
        &again.base,
        &served.viewer,
        "/v1/operations/G/missions/m-ended",
    )
    .await;
    assert_eq!(detail.status(), 200);
    let detail: Value = detail.json().await.unwrap();
    assert_eq!(detail["runs"][0]["state"], "done");
    let hidden = get(
        &again.base,
        &served.viewer,
        "/v1/operations/L/missions/m-other",
    )
    .await;
    assert_eq!(hidden.status(), 404);
}

#[tokio::test]
async fn live_frames_win_over_a_record_unless_it_has_closed() {
    let served = served().await;
    record(
        &served.registry,
        "m-verifying",
        "G",
        "verifying",
        RunStatus::Active,
    );
    record(&served.registry, "m-ended", "G", "done", RunStatus::Ended);
    forget_gateways(&served.registry);
    let again = restarted(&served).await;
    for (mission, run) in [
        ("m-verifying", "run-m-verifying"),
        ("m-ended", "run-m-ended"),
    ] {
        let (operation, mission, run) = (
            OperationId::new("G").unwrap(),
            MissionId::new(mission).unwrap(),
            RunId::new(run).unwrap(),
        );
        again
            .gateway
            .register_run(
                STATION_TOKEN,
                operation.clone(),
                mission.clone(),
                run.clone(),
            )
            .await
            .unwrap();
        again
            .gateway
            .publish_lifecycle(
                STATION_TOKEN,
                LifecycleEvent {
                    operation_id: operation,
                    mission_id: mission,
                    run_id: run,
                    state: RunState::Working,
                    reason: None,
                    sequence: 4,
                },
            )
            .await
            .unwrap();
    }

    let board = again.gateway.board_runs().await;
    let find = |run: &str| board.iter().find(|entry| entry.run_id == run).unwrap();
    let live = find("run-m-verifying");
    assert_eq!(live.state.as_deref(), Some("working"));
    assert_eq!(live.sequence, 4);
    assert_eq!(live.station_id.as_deref(), Some("worker"));
    assert_eq!(find("run-m-ended").state.as_deref(), Some("done"));
    // The first gateway still runs and may say so again at any moment, with a Run of its own.
    for run in ["run-m-verifying", "run-m-ended"] {
        let held = board.iter().filter(|entry| entry.run_id == run).count();
        assert_eq!(held, 1, "one entry per Run, however it is known");
    }
}

#[tokio::test]
async fn the_board_keeps_the_most_recently_updated_records_within_its_bound() {
    let served = served().await;
    record(&served.registry, "m-ended", "G", "done", RunStatus::Ended);
    let mut limits = ai6::UnexLimits::default();
    limits.gateway.board_runs = ai6::Limit::at(1);
    forget_gateways(&served.registry);
    let again = restarted_with(&served, limits).await;

    assert_eq!(again.gateway.board_runs().await.len(), 1);
}

#[tokio::test]
async fn the_runs_of_a_gateway_that_is_up_are_listed_by_another() {
    let served = served().await;
    let again = restarted(&served).await;
    // The gateway that registered them says it is up, once the other has read it.
    let started = std::time::Instant::now();
    loop {
        let runs = again.gateway.board_runs().await;
        if runs.iter().any(|run| run.run_id == "run-g")
            && runs.iter().any(|run| run.run_id == "run-l")
        {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "{runs:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_recorded_mission_is_not_also_listed_as_pending() {
    let served = served().await;
    record(&served.registry, "m-ended", "G", "done", RunStatus::Ended);
    served
        .registry
        .check_in(
            "worker",
            serde_json::from_value(serde_json::json!({
                "operations": ["G", "L"],
                "queue": [
                    {"mission_id": "m-ended", "operation_id": "G", "state": "queued"},
                    {"mission_id": "m-new", "operation_id": "G", "state": "queued"},
                ]
            }))
            .unwrap(),
        )
        .unwrap();
    let again = restarted(&served).await;

    let missions: Value = get(&again.base, &served.viewer, "/v1/missions")
        .await
        .json()
        .await
        .unwrap();
    let listed = |id: &str| {
        missions
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["mission_id"] == id)
            .count()
    };
    assert_eq!(listed("m-ended"), 1);
    assert_eq!(states(&missions, "m-ended"), ["done"]);
    assert_eq!(listed("m-new"), 1);
}

#[tokio::test]
async fn a_mission_is_listed_once_by_its_latest_run_not_by_a_superseded_one() {
    let served = served().await;
    for (id, number, state) in [
        ("old-1", 1, "verifying"),
        ("old-2", 2, "verifying"),
        ("old-3", 3, "done"),
    ] {
        let opened = served
            .registry
            .open_run(
                NewRun::builder(id, "m-redispatched", "worker")
                    .operation("G")
                    .provider_id(format!("run-{id}"))
                    .number(number, None)
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        served
            .registry
            .update_run(
                &opened.id,
                "worker",
                opened.fence,
                RunUpdate::default()
                    .result(RunResult::new(state))
                    .status(RunStatus::Ended),
            )
            .unwrap();
    }
    let again = restarted(&served).await;

    let board: Value = get(&again.base, &served.viewer, "/v1/board")
        .await
        .json()
        .await
        .unwrap();
    let rows: Vec<&Value> = board
        .as_array()
        .unwrap()
        .iter()
        .filter(|run| run["mission_id"] == "m-redispatched")
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["state"], "done");
    assert_eq!(rows[0]["run_id"], "run-old-3");
    assert_eq!(rows[0]["number"], 3, "how many Runs it has had");
}

/// What `/v1/missions` lists of `mission`, as the viewer reads it from `base`.
async fn listed_mission(base: &str, viewer: &str, mission: &str) -> Value {
    let missions: Value = get(base, viewer, "/v1/missions")
        .await
        .json()
        .await
        .unwrap();
    missions
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["mission_id"] == mission)
        .cloned()
        .unwrap_or_else(|| panic!("{mission} is not listed: {missions}"))
}

#[tokio::test]
async fn an_ended_missions_brief_and_runs_survive_a_station_restart() {
    let served = served().await;
    let filed: ai6::Brief = serde_json::from_value(serde_json::json!({
        "title": "Inspect the test stand",
        "body": "Read the sensor history.",
        "operation": "G",
    }))
    .unwrap();
    let filed = served
        .registry
        .enter_brief(&filed, &ai6::MissionEntry::person(Some("G")))
        .unwrap();
    let mission = filed.key();
    let launch = crate::LaunchManifest {
        name: Some("Inspect".to_owned()),
        prompt: filed.prompt(),
        agent_id: Some("technical-officer".to_owned()),
        role_id: None,
        handler_provider: "claude".to_owned(),
        terminal_provider: "pty".to_owned(),
        working_directory: "/work".to_owned(),
        model: None,
        effort: None,
        environment_keys: Vec::new(),
        station_id: "worker".to_owned(),
        theater_id: None,
        mode: ai6::ExecutionMode::RemoteHands,
        provenance: None,
    };
    let client = reqwest::Client::new();
    let run = format!("run-{mission}");
    let registered = client
        .post(format!("{}/v1/station/runs", served.base))
        .bearer_auth(STATION_TOKEN)
        .json(&serde_json::json!({
            "operation_id": "G",
            "mission_id": mission,
            "run_id": run,
            "station": "worker",
            "mission": launch,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), 201);
    for (sequence, state) in [(1, "working"), (2, "verifying"), (3, "done")] {
        let reported = client
            .post(format!(
                "{}/v1/station/runs/{run}/lifecycle/{sequence}",
                served.base
            ))
            .bearer_auth(STATION_TOKEN)
            .json(&serde_json::json!({
                "operation_id": "G", "mission_id": mission, "state": state
            }))
            .send()
            .await
            .unwrap();
        assert!(reported.status().is_success(), "{}", reported.status());
    }
    record(&served.registry, &mission, "G", "done", RunStatus::Ended);

    let before = listed_mission(&served.base, &served.viewer, &mission).await;
    assert_eq!(before["runs"][0]["state"], "done");
    assert_eq!(before["brief"]["agent_id"], "technical-officer");
    assert_eq!(before["brief"]["prompt"], filed.prompt());

    forget_gateways(&served.registry);
    let again = restarted(&served).await;
    // A gateway reads the shared briefs in the background once it has started.
    tokio::time::timeout(Duration::from_secs(20), async {
        while again.gateway.briefs_shared().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the new gateway reads the shared briefs");
    let after = listed_mission(&again.base, &served.viewer, &mission).await;

    assert_eq!(after, before);
    assert!(
        after["runs"][0]["updated_at"]
            .as_f64()
            .is_some_and(|at| at > 0.0)
    );
    assert_eq!(after["history"].as_array().unwrap().len(), 1);
}

/// Files a brief for `operation` and ends it as done by `station`, with `verdict` on how it
/// ended; returns the Mission's key.
fn filed_done(
    registry: &(impl RegistryBackend + ?Sized),
    operation: &str,
    title: &str,
    station: &str,
    verdict: Option<ai6::OutcomeVerdict>,
) -> String {
    let brief: ai6::Brief = serde_json::from_value(serde_json::json!({
        "title": title, "body": "Do the work.", "id": title, "operation": operation,
    }))
    .unwrap();
    let brief = registry
        .enter_brief(&brief, &ai6::MissionEntry::person(Some(operation)))
        .unwrap();
    let claimed = registry.claim_new(Some(&brief.key())).unwrap().unwrap();
    registry
        .finish(
            &claimed,
            &ai6::MissionOutcome::Done(ai6::Ended {
                station: Some(station.to_owned()),
                verdict: verdict.map(|found| ai6::MissionVerdict::new(found, "person", 1.0, None)),
                ..ai6::Ended::default()
            }),
            true,
            None,
            None,
        )
        .unwrap();
    brief.key()
}

#[tokio::test]
async fn a_listed_mission_carries_its_filed_disposition_not_its_runs_state() {
    let served = served().await;
    // A settled brief whose last Run still says stalled, and a Run no brief was filed for.
    let settled = filed_done(
        &served.registry,
        "G",
        "Settled",
        "worker",
        Some(ai6::OutcomeVerdict::Confirmed),
    );
    record(
        &served.registry,
        &settled,
        "G",
        "stalled",
        RunStatus::Active,
    );
    record(
        &served.registry,
        "m-unfiled",
        "G",
        "stalled",
        RunStatus::Active,
    );

    let missions: Value = get(&served.base, &served.viewer, "/v1/missions")
        .await
        .json()
        .await
        .unwrap();
    let found = |id: &str| {
        missions
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["mission_id"] == id)
            .unwrap_or_else(|| panic!("{id} is not listed: {missions}"))
    };
    let disposition = &found(&settled)["disposition"];
    assert_eq!(disposition["state"], "done", "{missions}");
    assert_eq!(disposition["outcome"], "done", "{missions}");
    assert_eq!(disposition["verdict"], "confirmed", "{missions}");
    assert_eq!(disposition["owner"], "worker", "{missions}");
    assert!(
        found("m-unfiled").get("disposition").is_none(),
        "a Mission no brief was filed for has no disposition: {missions}"
    );
}

/// Files the brief `title` for Operation `G` and claims it, as a window of a Sleeper whose
/// windows are one standing Mission when `standing`; returns the Mission's key.
fn filed_claimed(
    registry: &(impl RegistryBackend + ?Sized),
    title: &str,
    standing: bool,
) -> String {
    let brief: ai6::Brief = serde_json::from_value(serde_json::json!({
        "title": title, "body": "Do the work.", "id": title, "operation": "G",
        "data": {"sleeper": {
            "operation": "G", "name": "nightly", "window": "20261025T0300Z", "standing": standing,
        }},
    }))
    .unwrap();
    let brief = registry
        .enter_brief(&brief, &ai6::MissionEntry::person(Some("G")))
        .unwrap();
    registry.claim_new(Some(&brief.key())).unwrap().unwrap();
    brief.key()
}

#[tokio::test]
async fn a_standing_mission_shows_the_exposure_its_next_run_will_use() {
    use crate::controls::tests::{ROLES, served_with_roster};

    let roster = ai6::directorates::m::roster::Roster::builder()
        .operation(ai6::directorates::m::roster::Operation::new("G"))
        .build()
        .unwrap();
    let source = std::sync::Arc::new(ai6::MemoryProvider::new(roster));
    let served = served_with_roster(ROLES, Some(source.clone())).await;
    let standing = filed_claimed(&served.registry, "Nightly", true);
    let single = filed_claimed(&served.registry, "Once", false);
    for mission in [&standing, &single] {
        record(&served.registry, mission, "G", "done", RunStatus::Ended);
    }
    let shown = |mission: String| {
        let (base, viewer) = (served.base.clone(), served.viewer.clone());
        async move {
            get(
                &base,
                &viewer,
                &format!("/v1/operations/G/missions/{mission}"),
            )
            .await
            .json::<Value>()
            .await
            .unwrap()
        }
    };

    let detail = shown(standing.clone()).await;
    assert_eq!(
        detail["next_exposure"]["restrictions"],
        serde_json::json!(["proposals", "approvals", "cables", "secrets", "issues"]),
        "the default policy restricts everything: {detail}"
    );
    assert!(detail["next_exposure"]["roster_revision"].is_string());
    assert!(
        shown(single).await.get("next_exposure").is_none(),
        "a Mission that is not standing has no next exposure"
    );
}

#[tokio::test]
async fn a_board_run_row_at_the_route_says_what_it_is_for_the_person() {
    let served = served().await;
    record(
        &served.registry,
        "m-verifying",
        "G",
        "verifying",
        RunStatus::Active,
    );
    record(
        &served.registry,
        "m-failed",
        "G",
        "failed",
        RunStatus::Ended,
    );
    record(&served.registry, "m-done", "G", "done", RunStatus::Ended);
    let missions: Value = get(&served.base, &served.viewer, "/v1/missions")
        .await
        .json()
        .await
        .unwrap();
    let attention = |mission: &str| {
        missions
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["mission_id"] == mission)
            .unwrap_or_else(|| panic!("no {mission} in {missions}"))["runs"][0]["attention"]
            .clone()
    };
    assert_eq!(attention("m-verifying"), "needs_person");
    assert_eq!(attention("m-failed"), "worth_a_look");
    assert!(attention("m-done").is_null(), "{missions}");
}

#[tokio::test]
async fn a_source_s_polls_are_told_to_who_reads_its_operation_and_its_words_to_who_reads_the_station()
 {
    let served = crate::controls::tests::served_with(
        r#"
        [role.reader]
        actions = ["mission.read"]

        [role.keeper]
        actions = ["mission.read", "station.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "operation:G"
        role = "reader"

        [[rule]]
        subject = "person:operator-007"
        scope = "*"
        role = "keeper"
        "#,
    )
    .await;
    let poll = |source: &str| {
        serde_json::json!({
            "source": source, "every": 60.0, "state": "failed",
            "last_started": 90.0, "last_completed": 95.0, "last_ok": 30.0,
            "failed": {"step": "fetch", "error": "GET https://tracker.internal/api: timed out"},
            "cursor_updated": null, "cursor_age_secs": null,
        })
    };
    served
        .registry
        .check_in(
            "worker",
            serde_json::from_value(serde_json::json!({
                "operations": ["G", "L"],
                "source_polls": [poll("G/gh"), poll("L/jira")],
            }))
            .unwrap(),
        )
        .unwrap();
    let polls = async |token: &str| {
        let board: Value = get(&served.base, token, "/v1/stations")
            .await
            .json()
            .await
            .unwrap();
        let stations = board["stations"].as_array().unwrap().clone();
        let worker = stations
            .into_iter()
            .find(|station| station["station_id"] == "worker")
            .unwrap();
        worker["source_polls"].clone()
    };
    assert_eq!(
        polls(&served.viewer).await,
        serde_json::json!([{
            "operation_id": "G", "source": "gh", "state": "failed", "every": 60.0,
            "last_started": 90.0, "last_completed": 95.0, "last_ok": 30.0,
            "failed": {"step": "fetch"},
        }]),
        "one Operation's reader: its times, nothing of the other's and no address"
    );
    let whole = polls(&served.operator).await;
    assert_eq!(whole.as_array().unwrap().len(), 2, "{whole}");
    assert_eq!(
        whole[1]["failed"]["error"],
        "GET https://tracker.internal/api: timed out"
    );
}
