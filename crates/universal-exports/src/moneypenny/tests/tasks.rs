//! `GET /v1/user/tasks` and the `tasks` tool: what an assistant queued for the person, and what
//! waits on them, each read as the caller.

use ai6::{NewRun, RunResult, RunStatus, RunUpdate};

use super::external::{EXTERNAL, external_tool, make_key, served_with_keys, text_of};
use super::outside_proposals::{
    confirm_proposal, fresh_sign_in, propose_mission, proposed_id, proposing_key,
};
use super::*;

async fn tasks_of(served: &Served, bearer: &str) -> Value {
    let response = reqwest::Client::new()
        .get(format!("{}/v1/user/tasks", served.base))
        .bearer_auth(bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

/// The ID of the Mission titled `title` in Operation G.
fn mission_titled(served: &Served, title: &str) -> String {
    served
        .registry
        .filed_briefs("G", 100)
        .unwrap()
        .into_iter()
        .find(|filed| filed.brief.title == title)
        .unwrap_or_else(|| panic!("no Mission titled {title:?}"))
        .brief
        .key()
}

/// Records a Run of `mission` in G that ended in `state`.
fn end_run(served: &Served, mission: &str, state: &str) {
    let opened = served
        .registry
        .open_run(
            NewRun::builder(format!("run-of-{mission}"), mission, "worker")
                .operation("G")
                .provider_id(format!("provider-{mission}"))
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

/// A Mission an outside assistant proposed and the person confirmed.
async fn queued_through_a_key(served: &Served, title: &str) {
    let (_, key) = proposing_key(served).await;
    let id = proposed_id(&propose_mission(served, &key, title).await);
    let fresh = fresh_sign_in(served, "operator-007").await;
    assert_eq!(
        confirm_proposal(served, &fresh, &id).await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn tasks_shows_the_mission_queued_and_then_done() {
    let served = served_with_keys(AssistantConfig::default()).await;
    queued_through_a_key(&served, "Ship it").await;
    let mission = mission_titled(&served, "Ship it");

    let before = tasks_of(&served, &served.operator).await;
    let queued = before["queued"].as_array().unwrap();
    assert_eq!(queued.len(), 1, "{before}");
    assert_eq!(queued[0]["mission"]["mission_id"], mission);
    assert_eq!(queued[0]["via"], "assistant");
    assert_eq!(queued[0]["state"], "queued");
    assert!(queued[0]["updated"].as_f64().unwrap() > 0.0);
    assert_eq!(
        queued[0]["link"],
        format!("app:/missions?operation_id=G&mission_id={mission}")
    );
    // A Mission nobody asked an assistant for is not a task.
    assert!(!before.to_string().contains("mission-g\""), "{before}");

    end_run(&served, &mission, "done");
    let after = tasks_of(&served, &served.operator).await;
    let queued = after["queued"].as_array().unwrap();
    assert_eq!(queued.len(), 1, "{after}");
    assert_eq!(queued[0]["state"], "done", "{after}");
    assert_eq!(queued[0]["mission"]["runs"][0]["state"], "done");
}

#[tokio::test]
async fn a_mission_she_queued_is_a_task_with_her_name_on_it() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (mut app, job) = accepted(&served, &served.operator, "Queue a Mission.").await;
    let proposed = call_tool(
        &served,
        &job.mcp_token,
        "propose_mission",
        json!({"operation_id": "G", "title": "Hers", "prompt": "Make CI green."}),
    )
    .await;
    assert_eq!(proposed["isError"], false, "{proposed}");
    let frames = finish(&served, &mut app, &job).await;
    let id = proposal_of(&frames)["id"].as_str().unwrap().to_owned();
    app.send(WsMessage::Text(
        json!({"type": "confirm", "proposal": id})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    receive_until(&mut app, |frame| {
        frame["type"] == "proposal" && frame["proposal"]["status"] == "done"
    })
    .await;

    let tasks = tasks_of(&served, &served.operator).await;
    assert_eq!(tasks["queued"][0]["via"], "moneypenny", "{tasks}");
    assert_eq!(
        tasks["queued"][0]["mission"]["mission_id"],
        mission_titled(&served, "Hers")
    );
}

#[tokio::test]
async fn a_task_is_the_callers_own_and_read_as_the_caller() {
    let served = served_with_keys(AssistantConfig::default()).await;
    queued_through_a_key(&served, "Mine").await;
    let mission = mission_titled(&served, "Mine");
    // Someone who reads G but did not ask for it has none.
    let viewer = tasks_of(&served, &served.viewer).await;
    assert_eq!(viewer["queued"], json!([]), "{viewer}");
    // A key that carries no `mission.read` reads none of G's.
    let (_, narrowed) = make_key(&served, &served.operator, &[EXTERNAL]).await;
    let told = tasks_of(&served, &narrowed).await;
    assert_eq!(told["queued"], json!([]), "{told}");
    // Narrowed to G, it reads it.
    let (_, key) = make_key(
        &served,
        &served.operator,
        &[EXTERNAL, "mission.read@operation:G"],
    )
    .await;
    let told = tasks_of(&served, &key).await;
    assert_eq!(
        told["queued"][0]["mission"]["mission_id"], mission,
        "{told}"
    );
    // An unknown credential is refused.
    let refused = reqwest::Client::new()
        .get(format!("{}/v1/user/tasks", served.base))
        .bearer_auth("not-a-credential")
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_tasks_tool_and_the_route_answer_the_same_on_both_endpoints() {
    let served = served_with_keys(AssistantConfig::default()).await;
    queued_through_a_key(&served, "Same").await;
    let (_, key) = make_key(
        &served,
        &served.operator,
        &[EXTERNAL, "mission.read@operation:G"],
    )
    .await;
    let route = tasks_of(&served, &key).await;
    let by_key = external_tool(&served, &key, "tasks", json!({})).await;
    assert_eq!(by_key["isError"], false, "{by_key}");
    let text = text_of(&by_key);
    assert!(text.starts_with("<ai6-data tool=\"tasks\">"), "{text}");
    let inner = text
        .trim_start_matches("<ai6-data tool=\"tasks\">\n")
        .trim_end_matches("\n</ai6-data>")
        .replace("\\u003c", "<");
    let told: Value = serde_json::from_str(&inner).unwrap();
    assert_eq!(told["queued"], route["queued"]);
    // Her own endpoint too, as the person.
    let (_app, job) = accepted(&served, &served.operator, "What did you queue?").await;
    let hers = call_tool(&served, &job.mcp_token, "tasks", json!({})).await;
    assert_eq!(hers["isError"], false, "{hers}");
    assert!(
        text_of(&hers).contains(&mission_titled(&served, "Same")),
        "{hers}"
    );
}

#[tokio::test]
async fn what_waits_on_the_person_is_in_tasks_and_an_assistant_is_not_told_of_proposals() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let proposal = proposed_id(&propose_mission(&served, &key, "Waiting").await);
    // The person, in the app, sees what the assistant proposed.
    let own = tasks_of(&served, &served.operator).await;
    let waiting = own["waiting"].as_array().unwrap();
    assert!(
        waiting
            .iter()
            .any(|item| item["kind"] == "assistant_proposal" && item["entity"]["id"] == proposal),
        "{own}"
    );
    // A key is not told, nor is a tool.
    let by_key = tasks_of(&served, &key).await;
    assert!(
        !by_key.to_string().contains("assistant_proposal"),
        "{by_key}"
    );
    let told = external_tool(&served, &key, "tasks", json!({})).await;
    assert!(!text_of(&told).contains("assistant_proposal"), "{told}");
    assert!(!text_of(&told).contains("Waiting"), "{told}");
}

use super::brief::{brief_of, file_queued, queued_ids, run_in};
use super::external::served_with_limits;

/// Limits that let one call read the briefs of `reads` Missions.
fn reads_of(reads: usize) -> ai6::UnexLimits {
    let mut limits = ai6::UnexLimits::default();
    limits.timeline.attention_reads = ai6::Limit::at(reads as u64);
    limits
}

/// Four Missions queued through an assistant for the operator, each with a Run that ended a
/// second after the one before it; the first and the time after the second.
async fn four_in_a_row(served: &Served) -> (Vec<String>, f64) {
    let (mut ids, mut between) = (Vec::new(), 0.0);
    for (at, title) in ["One", "Two", "Three", "Four"].into_iter().enumerate() {
        let id = file_queued(served, "G", title, "operator-007", 60.0);
        run_in(served, &id, "G", "done", true);
        ids.push(id);
        if at == 1 {
            between = now() + 0.5;
        }
        tokio::time::sleep(Duration::from_millis(1_100)).await;
    }
    (ids, between)
}

fn gap_of(told: &Value) -> Option<&Value> {
    told["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|read| read["source"] == "queued_missions")
}

#[tokio::test]
async fn more_missions_than_the_reads_bound_gives_the_newest_and_an_incomplete_answer() {
    let served = served_with_limits(reads_of(3)).await;
    let (ids, _) = four_in_a_row(&served).await;

    let told = tasks_of(&served, &served.operator).await;
    let listed: Vec<&str> = told["queued"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["mission"]["mission_id"].as_str().unwrap())
        .collect();
    assert_eq!(listed, [ids[3].as_str(), ids[2].as_str()], "{told}");
    assert_eq!(told["complete"], false, "{told}");
    assert_eq!(told["queued_omitted"], 2, "{told}");
    assert_eq!(gap_of(&told).unwrap()["status"], "partial", "{told}");

    // The brief says the same, and never calls it clear.
    let brief = brief_of(&served, &served.operator, "?since=0").await;
    assert_eq!(queued_ids(&brief).len(), 2, "{brief}");
    assert_eq!(brief["complete"], false);
    assert_eq!(brief["clear"], false);
    assert_eq!(brief["queued_omitted"], 2);
    assert!(
        brief["headline"]
            .as_str()
            .unwrap()
            .contains("could not be read")
    );
}

#[tokio::test]
async fn a_bound_that_holds_every_mission_reads_them_all_and_is_complete() {
    let served = served_with_limits(reads_of(5)).await;
    let (ids, _) = four_in_a_row(&served).await;
    let told = tasks_of(&served, &served.operator).await;
    assert_eq!(
        told["queued"].as_array().unwrap().len(),
        ids.len(),
        "{told}"
    );
    assert_eq!(told["queued_omitted"], 0);
    assert_eq!(told["complete"], true, "{told}");
    assert_eq!(gap_of(&told).unwrap()["status"], "checked");
}

#[tokio::test]
async fn since_drops_missions_before_their_briefs_are_read_so_it_bounds_the_work() {
    // Five Missions (the fixture's among them, not started and so newest) would pass the bound
    // of three; the three that did not change before `since` do not.
    let served = served_with_limits(reads_of(3)).await;
    let (ids, between) = four_in_a_row(&served).await;
    let told = brief_of(&served, &served.operator, &format!("?since={between}")).await;
    assert_eq!(
        queued_ids(&told),
        {
            let mut both = vec![ids[2].clone(), ids[3].clone()];
            both.sort();
            both
        },
        "{told}"
    );
    assert_eq!(told["queued_omitted"], 0, "{told}");
    assert_eq!(gap_of(&told).unwrap()["status"], "checked", "{told}");
    assert_eq!(told["complete"], true, "{told}");
}

#[tokio::test]
async fn a_brief_that_cannot_be_read_makes_the_answer_incomplete() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let good = file_queued(&served, "G", "Fine", "operator-007", 60.0);
    run_in(&served, &good, "G", "done", true);
    let bad = file_queued(&served, "G", "Broken", "operator-007", 60.0);
    served
        .registry
        .claim_with_lease(
            Some(&bad),
            "worker",
            Duration::from_secs(600),
            ai6::LeaseMeta::default(),
        )
        .unwrap()
        .unwrap();
    run_in(&served, &bad, "G", "working", false);
    std::fs::write(
        served
            ._directory
            .path()
            .join("claimed")
            .join(format!("{bad}.json")),
        b"{ not a brief",
    )
    .unwrap();

    let told = tasks_of(&served, &served.operator).await;
    // What could be read is listed; what could not is said, and the answer is incomplete.
    assert_eq!(told["queued"].as_array().unwrap().len(), 1, "{told}");
    assert_eq!(told["queued"][0]["mission"]["mission_id"], good);
    assert_eq!(told["complete"], false, "{told}");
    let gap = gap_of(&told).unwrap();
    assert_eq!(gap["status"], "partial", "{told}");
    assert!(
        gap["unavailable"][0]
            .as_str()
            .unwrap()
            .contains("could not be read"),
        "{told}"
    );
}
