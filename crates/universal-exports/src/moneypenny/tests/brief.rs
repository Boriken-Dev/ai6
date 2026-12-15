//! `GET /v1/user/brief?since=` and the `brief` tool: what waits for the person and what changed
//! since a time the caller names, derived on each request as the caller.

use ai6::directorates::registry::factors::FactorStore;
use ai6::{
    Finding, FindingKind, NewRun, Origin, Provenance, RunResult, RunStatus, RunUpdate, Vetting,
};

use super::external::{EXTERNAL, external_tool, make_key, mint_session, served_with_keys, text_of};
use super::outside_proposals::{
    confirm_proposal, fresh_sign_in, propose_mission, proposed_id, proposing_key,
};
use super::*;

async fn brief_at(served: &Served, bearer: &str, query: &str) -> reqwest::Response {
    reqwest::Client::new()
        .get(format!("{}/v1/user/brief{query}", served.base))
        .bearer_auth(bearer)
        .send()
        .await
        .unwrap()
}

pub(super) async fn brief_of(served: &Served, bearer: &str, query: &str) -> Value {
    let response = brief_at(served, bearer, query).await;
    assert_eq!(response.status(), StatusCode::OK, "{query}");
    response.json().await.unwrap()
}

/// The kinds and entity IDs of a brief's items.
pub(super) fn item_ids(brief: &Value) -> Vec<String> {
    brief["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

/// The IDs of the Missions a brief lists as queued through an assistant.
pub(super) fn queued_ids(brief: &Value) -> Vec<String> {
    let mut ids: Vec<String> = brief["queued"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["mission"]["mission_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

/// Holds a brief for review in Operation G since `at`.
fn hold(served: &Served, title: &str, at: f64) -> String {
    let brief: ai6::Brief = serde_json::from_value(json!({
        "title": title, "body": "words", "id": format!("held-{title}"),
        "source": "source:github", "operation": "G",
    }))
    .unwrap();
    served.registry.submit_brief(&brief).unwrap();
    let vetting = Vetting::from_findings(vec![Finding::new(
        FindingKind::Duplicate,
        "the same title as other work",
    )]);
    served
        .registry
        .hold_brief("G", &brief.key(), &vetting, at)
        .unwrap()
        .unwrap();
    brief.key()
}

/// Files a Mission of `operation` for `principal`, queued through an assistant `age` seconds
/// ago, as the gateway files one from a confirmed proposal.
pub(super) fn file_queued(
    served: &Served,
    operation: &str,
    title: &str,
    principal: &str,
    age: f64,
) -> String {
    let entered = served
        .registry
        .allot_mission_id(&ai6::MissionEntry::person(Some(operation)))
        .unwrap();
    let mut brief: ai6::Brief = serde_json::from_value(json!({
        "title": title, "id": entered.mission_id, "mission_id": entered.mission_id,
        "handle": entered.handle, "operation": operation, "source": "universal-exports",
    }))
    .unwrap();
    brief.provenance = Some(
        Provenance::new(
            Origin::Operator,
            &brief,
            "universal-exports",
            (now() - age) as i64,
        )
        .principal(principal)
        .reference(format!("assistant:key:{title}")),
    );
    served.registry.submit_brief(&brief).unwrap();
    brief.key()
}

/// Records a Run of `mission` in `operation`, in `state`, closed when `ended`.
pub(super) fn run_in(served: &Served, mission: &str, operation: &str, state: &str, ended: bool) {
    let opened = served
        .registry
        .open_run(
            NewRun::builder(format!("run-of-{mission}"), mission, "worker")
                .operation(operation)
                .provider_id(format!("provider-{mission}"))
                .build(),
            Duration::from_secs(600),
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
                .status(if ended {
                    RunStatus::Ended
                } else {
                    RunStatus::Active
                }),
        )
        .unwrap();
}

#[tokio::test]
async fn the_brief_lists_a_held_brief_and_a_mission_done_since_and_an_earlier_since_adds_older_changes()
 {
    let served = served_with_keys(AssistantConfig::default()).await;
    let held = hold(&served, "Crash", now() - 3_600.0);
    let older = file_queued(&served, "G", "Older", "operator-007", 5_000.0);
    let newer = file_queued(&served, "G", "Newer", "operator-007", 100.0);
    run_in(&served, &newer, "G", "done", true);
    let since = now() - 1_000.0;

    let brief = brief_of(&served, &served.operator, &format!("?since={since}")).await;
    // What waits is there whatever `since` says.
    assert!(
        item_ids(&brief).contains(&format!("held_brief:G:{held}")),
        "{brief}"
    );
    // The Mission done since is listed, and the one that changed before is not.
    assert_eq!(queued_ids(&brief), vec![newer.clone()], "{brief}");
    assert_eq!(brief["queued"][0]["state"], "done");
    assert_eq!(brief["queued"][0]["via"], "assistant");
    assert_eq!(brief["capped"], false);
    assert!((brief["since"].as_f64().unwrap() - since).abs() < 1.0);

    // An earlier `since` adds the older change.
    let earlier = brief_of(
        &served,
        &served.operator,
        &format!("?since={}", now() - 10_000.0),
    )
    .await;
    let mut both = vec![older, newer];
    both.sort();
    assert_eq!(queued_ids(&earlier), both, "{earlier}");
    assert!(item_ids(&earlier).contains(&format!("held_brief:G:{held}")));

    // A `since` after every change lists no Mission, and still lists what waits.
    let later = brief_of(
        &served,
        &served.operator,
        &format!("?since={}", now() + 3_600.0),
    )
    .await;
    assert_eq!(queued_ids(&later), Vec::<String>::new(), "{later}");
    assert!(item_ids(&later).contains(&format!("held_brief:G:{held}")));
    assert_eq!(later["capped"], false);
}

#[tokio::test]
async fn a_key_narrowed_to_one_operation_is_briefed_only_of_it() {
    let served = served_with_keys(AssistantConfig::default()).await;
    // The administrator reads G and L; a Mission blocked in each waits on them.
    let (in_g, in_l) = (
        file_queued(&served, "G", "In G", "admin-007", 50.0),
        file_queued(&served, "L", "In L", "admin-007", 50.0),
    );
    run_in(&served, &in_g, "G", "blocked", false);
    run_in(&served, &in_l, "L", "blocked", false);
    let (_, key) = make_key(
        &served,
        &served.admin,
        &[EXTERNAL, "mission.read@operation:G"],
    )
    .await;

    let since = format!("?since={}", now() - 600.0);
    let person = brief_of(&served, &served.admin, &since).await;
    let ids = item_ids(&person);
    assert!(
        ids.iter().any(|id| id.starts_with("blocked_run:G:"))
            && ids.iter().any(|id| id.starts_with("blocked_run:L:")),
        "{ids:?}"
    );
    assert_eq!(queued_ids(&person).len(), 2);

    let narrowed = brief_of(&served, &key, &since).await;
    let ids = item_ids(&narrowed);
    assert!(
        ids.iter().any(|id| id.starts_with("blocked_run:G:")),
        "{ids:?}"
    );
    assert!(
        !ids.iter().any(|id| id.contains(":L:")),
        "the key read something of L: {ids:?}"
    );
    assert_eq!(queued_ids(&narrowed), vec![in_g.clone()], "{narrowed}");
    assert!(!narrowed.to_string().contains("In L"), "{narrowed}");

    // The tool answers the same as the route, for the same key.
    let told = external_tool(
        &served,
        &key,
        "brief",
        json!({"since": (now() - 600.0) as u64}),
    )
    .await;
    assert_eq!(told["isError"], false, "{told}");
    let text = text_of(&told);
    assert!(text.starts_with("<ai6-data tool=\"brief\">"), "{text}");
    let inner = text
        .trim_start_matches("<ai6-data tool=\"brief\">\n")
        .trim_end_matches("\n</ai6-data>")
        .replace("\\u003c", "<");
    let told: Value = serde_json::from_str(&inner).unwrap();
    assert_eq!(queued_ids(&told), queued_ids(&narrowed));
    assert_eq!(item_ids(&told), item_ids(&narrowed));
}

#[tokio::test]
async fn the_tool_and_the_route_answer_the_same_on_her_endpoint_and_the_outside_one() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let held = hold(&served, "Same", now() - 60.0);
    let (_, key) = proposing_key(&served).await;
    let route = brief_of(&served, &key, "?since=0").await;
    let outside = external_tool(&served, &key, "brief", json!({"since": 0})).await;
    assert_eq!(outside["isError"], false, "{outside}");
    assert!(text_of(&outside).contains(&format!("held_brief:G:{held}")));
    let (_app, job) = accepted(&served, &served.operator, "Brief me.").await;
    let hers = call_tool(&served, &job.mcp_token, "brief", json!({})).await;
    assert_eq!(hers["isError"], false, "{hers}");
    assert!(text_of(&hers).contains(&format!("held_brief:G:{held}")));
    assert!(item_ids(&route).contains(&format!("held_brief:G:{held}")));
}

#[tokio::test]
async fn no_assistant_is_told_what_another_proposed() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, proposer) = proposing_key(&served).await;
    let id = proposed_id(&propose_mission(&served, &proposer, "A secret plan").await);

    // The person, in the app, is told: it waits for their Confirm.
    let own = brief_of(&served, &served.operator, "").await;
    assert!(
        item_ids(&own).contains(&format!("assistant_proposal:{id}")),
        "{own}"
    );
    // Another assistant's key is not, by the route or by the tool; nor is a session token, nor
    // the proposing key itself.
    let (_, other) = make_key(
        &served,
        &served.operator,
        &[EXTERNAL, "mission.read@operation:G"],
    )
    .await;
    let session = mint_session(&served, &served.operator)
        .await
        .json::<Value>()
        .await
        .unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    for bearer in [&other, &proposer] {
        let route = brief_of(&served, bearer, "").await;
        assert!(
            !route.to_string().contains("assistant_proposal")
                && !route.to_string().contains("A secret plan"),
            "{route}"
        );
    }
    for bearer in [&other, &proposer, &session] {
        let told = external_tool(&served, bearer, "brief", json!({})).await;
        assert_eq!(told["isError"], false, "{told}");
        assert!(
            !text_of(&told).contains("A secret plan")
                && !text_of(&told).contains("assistant_proposal"),
            "{told}"
        );
    }
    let (_app, job) = accepted(&served, &served.operator, "Brief me.").await;
    let hers = call_tool(&served, &job.mcp_token, "brief", json!({})).await;
    assert!(!text_of(&hers).contains("A secret plan"), "{hers}");
    // Once the person confirms it, the Mission it queued is a change like any other.
    let fresh = fresh_sign_in(&served, "operator-007").await;
    assert_eq!(
        confirm_proposal(&served, &fresh, &id).await.status(),
        StatusCode::OK
    );
    let after = brief_of(&served, &other, "?since=0").await;
    assert_eq!(queued_ids(&after).len(), 1, "{after}");
}

#[tokio::test]
async fn since_is_bounded_by_the_timeline_limit_and_never_read_without_bound() {
    let served = served_with_keys(AssistantConfig::default()).await;
    // The default looks back seven days: a `since` before that starts there.
    let week = 7.0 * 86_400.0;
    let far = brief_of(&served, &served.operator, "?since=1").await;
    assert_eq!(far["capped"], true, "{far}");
    let started = far["since"].as_f64().unwrap();
    assert!((now() - week - started).abs() < 5.0, "{started}");
    // Left out, it starts there too, and that is no cap.
    let left_out = brief_of(&served, &served.operator, "").await;
    assert_eq!(left_out["capped"], false);
    assert!((left_out["since"].as_f64().unwrap() - started).abs() < 5.0);
    // A Mission that changed before the bound is not listed, however early `since` is.
    file_queued(&served, "G", "Ancient", "operator-007", week + 3_600.0);
    let listed = brief_of(&served, &served.operator, "?since=1").await;
    assert!(queued_ids(&listed).is_empty(), "{listed}");
    // A value that is not a time is refused.
    for bad in [
        "?since=-5",
        "?since=nan",
        "?since=inf",
        "?since=abc",
        "?until=5",
    ] {
        assert_eq!(
            brief_at(&served, &served.operator, bad).await.status(),
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    // An unknown credential is refused before anything is read.
    assert_eq!(
        brief_at(&served, "not-a-credential", "?since=0")
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn a_brief_keeps_nothing_and_asks_for_no_time_of_its_own() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let registry_before = served
        .registry
        .factor_documents("assistant-proposal")
        .unwrap();
    let first = brief_of(&served, &served.operator, "?since=0").await;
    let second = brief_of(&served, &served.operator, "?since=0").await;
    // The same ask answers the same: nothing was recorded between them.
    assert_eq!(item_ids(&first), item_ids(&second));
    assert_eq!(queued_ids(&first), queued_ids(&second));
    assert_eq!(
        served
            .registry
            .factor_documents("assistant-proposal")
            .unwrap(),
        registry_before
    );
    for key in ["last", "last_brief", "next", "timezone", "schedule"] {
        assert!(first.get(key).is_none(), "{key}");
    }
}
