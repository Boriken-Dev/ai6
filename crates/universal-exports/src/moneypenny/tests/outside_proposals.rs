//! What an assistant outside AI6 proposes through `/v1/mcp`: kept in the Registry, bound to its
//! key or session token, and confirmed only by the person, signed in, in Outer Office.

use ai6::directorates::registry::factors::{FactorChange, FactorStore};
use ai6::directorates::registry::knowledge::ReportQuery;
use ai6::directorates::registry::reports::ReportScope;
use ai6::wire::mcp_tokens::McpToken;

use super::external::{
    EXTERNAL, external, external_config, external_tool, fenced_value, make_key, mint_session,
    robot_key, served_with_keys, status_of, text_of,
};
use super::*;
use crate::moneypenny::proposals::FAMILY;

/// A key of the operator that may make proposals about Operation G's Missions.
pub(super) async fn proposing_key(served: &Served) -> (String, String) {
    make_key(
        served,
        &served.operator,
        &[
            EXTERNAL,
            "mission.read@operation:G",
            "mission.create@operation:G",
            "mission.control@operation:G",
        ],
    )
    .await
}

pub(super) async fn propose_mission(served: &Served, token: &str, title: &str) -> Value {
    external_tool(
        served,
        token,
        "propose_mission",
        json!({"operation_id": "G", "title": title, "prompt": "Make CI green."}),
    )
    .await
}

/// The ID a proposal tool answered.
pub(super) fn proposed_id(result: &Value) -> String {
    assert_eq!(result["isError"], false, "{result}");
    text_of(result)
        .strip_prefix("Proposed as ")
        .unwrap_or_else(|| panic!("not a proposal: {result}"))
        .split(':')
        .next()
        .unwrap()
        .to_owned()
}

async fn get_proposals(served: &Served, bearer: &str) -> reqwest::Response {
    reqwest::Client::new()
        .get(format!("{}/v1/user/assistant/proposals", served.base))
        .bearer_auth(bearer)
        .send()
        .await
        .unwrap()
}

/// What waits for the person who holds `bearer`.
async fn waiting(served: &Served, bearer: &str) -> Vec<Value> {
    let response = get_proposals(served, bearer).await;
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

async fn confirm_with(base: &str, bearer: &str, id: &str, digest: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{base}/v1/user/assistant/proposals/{id}/confirm"))
        .bearer_auth(bearer)
        .json(&json!({"digest": digest}))
        .send()
        .await
        .unwrap()
}

/// The digest of the card the person is shown now, as the list gives it.
fn card_digest(served: &Served, id: &str) -> String {
    let Some(text) = served.registry.factor_get(FAMILY, id).unwrap() else {
        return "no such proposal".to_owned();
    };
    let document: Value = serde_json::from_str(&text).unwrap();
    crate::moneypenny::digest(&format!(
        "{} {}",
        document["preview"].as_str().unwrap(),
        document["reads"].as_str().unwrap()
    ))
}

async fn confirm_at(served: &Served, base: &str, bearer: &str, id: &str) -> reqwest::Response {
    confirm_with(base, bearer, id, &card_digest(served, id)).await
}

pub(super) async fn confirm_proposal(served: &Served, bearer: &str, id: &str) -> reqwest::Response {
    confirm_at(served, &served.base, bearer, id).await
}

/// A sign-in of `person` that did not exist when the proposal was made.
pub(super) async fn fresh_sign_in(served: &Served, person: &str) -> String {
    crate::issue_access_token_record(
        Arc::new(served.registry.clone()),
        person.to_owned(),
        Duration::from_secs(600),
        ai6::TimeLimit::UNBOUNDED,
    )
    .await
    .ok()
    .unwrap()
    .token
}

async fn mission_count(served: &Served) -> usize {
    let missions: Vec<Value> = reqwest::Client::new()
        .get(format!("{}/v1/missions?operation=G", served.base))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    missions.len()
}

/// Puts every proposal's end in the past, as the clock moving on would.
fn run_out(served: &Served) {
    for (key, text) in served.registry.factor_documents(FAMILY).unwrap() {
        let mut document: Value = serde_json::from_str(&text).unwrap();
        document["expires_at"] = json!(now() - 1.0);
        served
            .registry
            .factor_update(FAMILY, &key, &mut |_| {
                Ok(FactorChange::Put(document.to_string()))
            })
            .unwrap();
    }
}

#[tokio::test]
async fn a_proposal_confirmed_from_a_fresh_sign_in_is_applied_and_audited() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (key_id, key) = proposing_key(&served).await;
    let before = mission_count(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    // Nothing changed: it waits.
    assert_eq!(mission_count(&served).await, before);

    let listed = waiting(&served, &served.operator).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["id"], id);
    assert_eq!(listed[0]["origin"], json!({"kind": "key", "id": key_id}));
    assert_eq!(listed[0]["status"], "pending");
    assert_eq!(listed[0]["card"]["tool"], "propose_mission");
    assert_eq!(listed[0]["card"]["request"]["method"], "POST");
    assert!(
        listed[0]["card"]["summary"]
            .as_str()
            .unwrap()
            .contains("Fix the build")
    );
    // Nothing it read carried a mark, so all of it counts as exposed.
    assert_eq!(listed[0]["exposed"], true);
    let lasts =
        listed[0]["expires_at"].as_f64().unwrap() - listed[0]["created_at"].as_f64().unwrap();
    assert!((86_399.0..=86_401.0).contains(&lasts), "{lasts}");

    let fresh = fresh_sign_in(&served, "operator-007").await;
    let confirmed = confirm_proposal(&served, &fresh, &id).await;
    assert_eq!(confirmed.status(), StatusCode::OK);
    let confirmed: Value = confirmed.json().await.unwrap();
    assert_eq!(confirmed["status"], "done", "{confirmed}");
    assert_eq!(confirmed["proposal"]["card"]["status"], "done");
    assert_eq!(mission_count(&served).await, before + 1);

    let audited = audits(&served, "assistant.external.confirmed");
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].actor, "operator-007");
    assert_eq!(audited[0].operation, "G");
    assert!(
        audited[0]
            .target
            .starts_with(&format!("key={key_id} {id} propose_mission body=sha256:")),
        "{}",
        audited[0].target
    );
    // It is taken: a second Confirm finds none, and nothing waits.
    assert_eq!(
        confirm_proposal(&served, &fresh, &id).await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(waiting(&served, &fresh).await.is_empty());
    assert_eq!(mission_count(&served).await, before + 1);
}

#[tokio::test]
async fn a_proposal_of_a_newer_gateway_is_listed_and_turned_down_and_not_confirmed_here() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let before = mission_count(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    super::external::as_a_newer_gateway(&served, FAMILY, &id);

    let listed = waiting(&served, &served.operator).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["id"], id);
    let refused = confirm_proposal(&served, &served.operator, &id).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let said = refused.text().await.unwrap();
    assert!(said.contains("a newer version"), "{said}");
    assert!(!said.contains("badge"), "{said}");
    assert_eq!(mission_count(&served).await, before);

    let cancelled = reqwest::Client::new()
        .delete(format!("{}/v1/user/assistant/proposals/{id}", served.base))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(cancelled.status(), StatusCode::OK);
    assert!(waiting(&served, &served.operator).await.is_empty());
}

#[tokio::test]
async fn a_confirmation_that_cannot_be_audited_runs_nothing_and_the_proposal_waits() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let before = mission_count(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);

    // The audit log's directory becomes a file, so nothing more can be written to it.
    let audit = served._directory.path().join("audit");
    std::fs::remove_dir_all(&audit).unwrap();
    std::fs::write(&audit, b"").unwrap();
    let refused = confirm_proposal(&served, &served.operator, &id).await;
    assert_eq!(refused.status(), StatusCode::OK);
    let refused: Value = refused.json().await.unwrap();
    assert_eq!(refused["status"], "failed", "{refused}");
    assert!(
        refused["result"]
            .as_str()
            .unwrap()
            .contains("could not be audited"),
        "{refused}"
    );

    std::fs::remove_file(&audit).unwrap();
    std::fs::create_dir_all(&audit).unwrap();
    assert_eq!(
        mission_count(&served).await,
        before,
        "the route did not run"
    );
    assert_eq!(waiting(&served, &served.operator).await.len(), 1);
    let confirmed: Value = confirm_proposal(&served, &served.operator, &id)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(confirmed["status"], "done", "{confirmed}");
    assert_eq!(mission_count(&served).await, before + 1);
}

#[tokio::test]
async fn another_persons_confirm_cancel_and_list_do_not_find_it() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);

    assert_eq!(
        confirm_proposal(&served, &served.admin, &id).await.status(),
        StatusCode::NOT_FOUND
    );
    let cancelled = reqwest::Client::new()
        .delete(format!("{}/v1/user/assistant/proposals/{id}", served.base))
        .bearer_auth(&served.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(cancelled.status(), StatusCode::NOT_FOUND);
    assert!(waiting(&served, &served.admin).await.is_empty());
    // It still waits for its own person, who may cancel it.
    assert_eq!(waiting(&served, &served.operator).await.len(), 1);
    assert!(audits(&served, "assistant.external.confirmed").is_empty());
    let cancelled = reqwest::Client::new()
        .delete(format!("{}/v1/user/assistant/proposals/{id}", served.base))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(cancelled.status(), StatusCode::OK);
    assert!(waiting(&served, &served.operator).await.is_empty());
}

#[tokio::test]
async fn a_mission_that_moved_answers_changed_and_calls_no_route_until_the_next_confirm() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    run_in_state(&served, "mission-m", "run-m", "working").await;
    let proposed = external_tool(
        &served,
        &key,
        "propose_mission_control",
        json!({"operation_id": "G", "mission_id": "mission-m", "action": "cancel"}),
    )
    .await;
    let id = proposed_id(&proposed);

    // The Mission moves on after the person was shown it.
    let moved = reqwest::Client::new()
        .post(format!("{}/v1/station/runs/run-m/lifecycle/2", served.base))
        .bearer_auth(STATION_TOKEN)
        .json(&json!({"operation_id": "G", "mission_id": "mission-m", "state": "done"}))
        .send()
        .await
        .unwrap();
    assert_eq!(moved.status(), StatusCode::ACCEPTED);

    let audited_before = served.registry.list_audit(500).unwrap().len();
    let first: Value = confirm_proposal(&served, &served.operator, &id)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(first["status"], "changed", "{first}");
    assert_eq!(first["proposal"]["id"], id);
    assert_eq!(first["proposal"]["status"], "pending");
    // Nothing was audited as confirmed and no route ran, for a route would have audited too.
    assert_eq!(
        served.registry.list_audit(500).unwrap().len(),
        audited_before
    );
    assert_eq!(waiting(&served, &served.operator).await.len(), 1);

    // The person read the new card: only now does Confirm act.
    let second: Value = confirm_proposal(&served, &served.operator, &id)
        .await
        .json()
        .await
        .unwrap();
    assert_ne!(second["status"], "changed", "{second}");
    assert_eq!(audits(&served, "assistant.external.confirmed").len(), 1);
    assert!(waiting(&served, &served.operator).await.is_empty());
}

#[tokio::test]
async fn a_key_or_a_session_token_never_confirms_lists_or_cancels() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    let session: McpToken = mint_session(&served, &served.operator)
        .await
        .json()
        .await
        .unwrap();
    for bearer in [&key, &session.token] {
        assert_eq!(
            confirm_proposal(&served, bearer, &id).await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            get_proposals(&served, bearer).await.status(),
            StatusCode::FORBIDDEN
        );
        let cancelled = reqwest::Client::new()
            .delete(format!("{}/v1/user/assistant/proposals/{id}", served.base))
            .bearer_auth(bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(cancelled.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(
        confirm_proposal(&served, "not-a-credential", &id)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(audits(&served, "assistant.external.confirmed").is_empty());
    assert_eq!(waiting(&served, &served.operator).await.len(), 1);
}

#[tokio::test]
async fn only_a_person_proposes_so_a_service_accounts_key_is_refused_at_the_endpoint() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let robot = robot_key(&served);
    let refused = external(
        &served,
        &robot,
        "tools/call",
        json!({"name": "propose_mission", "arguments": {
            "operation_id": "G", "title": "t", "prompt": "p"}}),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(served.registry.factor_documents(FAMILY).unwrap().is_empty());
    assert!(audits(&served, "assistant.external.mcp").is_empty());
}

#[tokio::test]
async fn the_seventeenth_proposal_is_refused_and_a_cancel_makes_room() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let mut ids = Vec::new();
    for number in 0..16 {
        ids.push(proposed_id(
            &propose_mission(&served, &key, &format!("Mission {number}")).await,
        ));
    }
    let refused = propose_mission(&served, &key, "One too many").await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text_of(&refused).contains("16 proposals"), "{refused}");
    assert_eq!(waiting(&served, &served.operator).await.len(), 16);

    let cancelled = reqwest::Client::new()
        .delete(format!(
            "{}/v1/user/assistant/proposals/{}",
            served.base, ids[0]
        ))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(cancelled.status(), StatusCode::OK);
    proposed_id(&propose_mission(&served, &key, "Room again").await);
    assert_eq!(waiting(&served, &served.operator).await.len(), 16);
}

#[tokio::test]
async fn a_raised_proposals_limit_holds_more_and_its_ttl_sets_the_expiry() {
    let served = served_with_keys(external_config(
        json!({"proposals": 2, "proposal_ttl": 100}),
    ))
    .await;
    let (_, key) = proposing_key(&served).await;
    proposed_id(&propose_mission(&served, &key, "One").await);
    proposed_id(&propose_mission(&served, &key, "Two").await);
    let refused = propose_mission(&served, &key, "Three").await;
    assert!(text_of(&refused).contains("2 proposals"), "{refused}");
    let listed = waiting(&served, &served.operator).await;
    let lasts =
        listed[0]["expires_at"].as_f64().unwrap() - listed[0]["created_at"].as_f64().unwrap();
    assert!((99.0..=101.0).contains(&lasts), "{lasts}");
}

#[tokio::test]
async fn revoking_the_key_removes_what_it_proposed_and_only_that() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (first_id, first) = proposing_key(&served).await;
    let (_, second) = proposing_key(&served).await;
    proposed_id(&propose_mission(&served, &first, "A").await);
    proposed_id(&propose_mission(&served, &first, "B").await);
    let kept = proposed_id(&propose_mission(&served, &second, "C").await);
    assert_eq!(waiting(&served, &served.operator).await.len(), 3);

    let revoked = reqwest::Client::new()
        .delete(format!("{}/v1/user/keys/{first_id}", served.base))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    let left = waiting(&served, &served.operator).await;
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0]["id"], kept);
    assert_eq!(served.registry.factor_documents(FAMILY).unwrap().len(), 1);
}

#[tokio::test]
async fn a_key_that_ended_another_way_takes_its_proposals_with_it() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (first_id, first) = proposing_key(&served).await;
    proposed_id(&propose_mission(&served, &first, "A").await);
    // The key's record goes without the revoke route, as an administrator's tooling would.
    served.registry.remove_api_key(&first_id).unwrap();
    assert!(waiting(&served, &served.operator).await.is_empty());
}

#[tokio::test]
async fn a_session_token_that_ends_takes_its_proposals_with_it() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let mut tokens = Vec::new();
    for _ in 0..3 {
        let minted: McpToken = mint_session(&served, &served.operator)
            .await
            .json()
            .await
            .unwrap();
        proposed_id(&propose_mission(&served, &minted.token, "From a session").await);
        tokens.push(minted);
    }
    assert_eq!(waiting(&served, &served.operator).await.len(), 3);

    // The person withdraws the first.
    let withdrawn = reqwest::Client::new()
        .delete(format!(
            "{}/v1/user/assistant/mcp-tokens/{}",
            served.base, tokens[0].id
        ))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(withdrawn.status(), StatusCode::OK);
    let left = waiting(&served, &served.operator).await;
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|item| item["origin"]["id"] != tokens[0].id));

    // The second runs out.
    crate::moneypenny::mcp::external::run_out_sessions(
        served.gateway.registry.clone().unwrap().as_ref(),
        Some(&tokens[1].id),
    );
    assert_eq!(
        status_of(&served, &tokens[1].token).await,
        StatusCode::UNAUTHORIZED
    );
    let left = waiting(&served, &served.operator).await;
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0]["origin"]["id"], tokens[2].id);

    // The third ends with the sign-in it was made with.
    served
        .registry
        .revoke_person_logins("operator-007", &[])
        .unwrap();
    let fresh = fresh_sign_in(&served, "operator-007").await;
    assert!(waiting(&served, &fresh).await.is_empty());
    assert!(served.registry.factor_documents(FAMILY).unwrap().is_empty());
}

#[tokio::test]
async fn an_expired_proposal_shows_as_expired_is_not_confirmed_and_leaves_with_the_next() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    run_out(&served);
    let before = mission_count(&served).await;
    assert_eq!(
        confirm_proposal(&served, &served.operator, &id)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(mission_count(&served).await, before);
    assert!(audits(&served, "assistant.external.confirmed").is_empty());

    // The list shows it as expired once and sweeps it, audited.
    let listed = waiting(&served, &served.operator).await;
    assert_eq!(listed[0]["status"], "expired", "{listed:?}");
    assert_eq!(listed[0]["card"]["status"], "expired");
    assert!(waiting(&served, &served.operator).await.is_empty());
    assert!(served.registry.factor_documents(FAMILY).unwrap().is_empty());
    assert_eq!(audits(&served, "assistant.external.expired").len(), 1);

    // An expired one left by no list no longer counts, and the next proposal sweeps it.
    proposed_id(&propose_mission(&served, &key, "Again").await);
    run_out(&served);
    proposed_id(&propose_mission(&served, &key, "Once more").await);
    assert_eq!(served.registry.factor_documents(FAMILY).unwrap().len(), 1);
    assert_eq!(audits(&served, "assistant.external.expired").len(), 2);
}

#[tokio::test]
async fn a_memory_write_from_the_endpoint_is_a_proposal_marked_exposed_in_every_scope() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (key_id, key) = proposing_key(&served).await;
    let filed = external_tool(
        &served,
        &key,
        "memory_write",
        json!({"title": "Likes tea", "summary": "tea", "text": "Prefers tea."}),
    )
    .await;
    assert_eq!(filed["isError"], false, "{filed}");
    let proposed = fenced_value(&filed, "memory_write");
    assert_eq!(proposed["outcome"], "proposed", "{filed}");
    assert_eq!(
        proposed["id"],
        Value::Null,
        "a new memory has no target: {filed}"
    );
    assert_eq!(proposed["scope"], "person:operator-007", "{filed}");

    // Nothing stands in the person's own memory: only a proposal, carrying the key as the
    // source that exposed it.
    let own = ReportScope::Person("operator-007".to_owned());
    let held = served
        .registry
        .report_candidates(std::slice::from_ref(&own), &ReportQuery::default())
        .unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
    assert!(held[0].is_proposal());
    assert_eq!(held[0].exposures, [format!("external:{key_id}")]);

    // Forgetting one is a proposal too: the memory stays.
    let (_app, job) = accepted(&served, &served.operator, "Remember tea.").await;
    let kept = call_tool(
        &served,
        &job.mcp_token,
        "memory_write",
        json!({"title": "Drinks", "text": "Coffee."}),
    )
    .await;
    assert_eq!(kept["isError"], false, "{kept}");
    let kept_id = fenced_value(&kept, "memory_write")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let forgotten = external_tool(
        &served,
        &key,
        "memory_forget",
        json!({"id": kept_id, "revision": 1}),
    )
    .await;
    assert_eq!(forgotten["isError"], false, "{forgotten}");
    let proposed = fenced_value(&forgotten, "memory_forget");
    assert_eq!(proposed["outcome"], "proposed", "{forgotten}");
    assert_eq!(proposed["id"], kept_id, "{forgotten}");
    let read = external_tool(&served, &key, "memory_read", json!({"id": kept_id})).await;
    assert_eq!(read["isError"], false, "the memory is still there: {read}");
}

#[tokio::test]
async fn an_invalid_proposal_is_refused_and_keeps_nothing() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let refused = external_tool(&served, &key, "propose_mission", json!({})).await;
    assert_eq!(refused["isError"], true, "{refused}");
    // A key without the right to make the change cannot propose it.
    let (_, narrow) = make_key(&served, &served.operator, &[EXTERNAL]).await;
    let refused = propose_mission(&served, &narrow, "Fix the build").await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text_of(&refused).starts_with("Refused"), "{refused}");
    assert!(served.registry.factor_documents(FAMILY).unwrap().is_empty());
    // Each call was audited as any other.
    assert_eq!(audits(&served, "assistant.external.mcp").len(), 2);
}

async fn attention_of(served: &Served, bearer: &str) -> Value {
    reqwest::Client::new()
        .get(format!("{}/v1/user/attention", served.base))
        .bearer_auth(bearer)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_waiting_proposal_is_an_attention_item_for_the_person() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    let own = attention_of(&served, &served.operator).await;
    let item = own["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "assistant_proposal")
        .unwrap_or_else(|| panic!("no item: {own}"));
    assert_eq!(item["id"], format!("assistant_proposal:{id}"));
    assert_eq!(item["entity"]["kind"], "assistant_proposal");
    assert_eq!(item["entity"]["id"], id);
    assert_eq!(item["condition"], "current");
    let read = own["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|read| read["source"] == "assistant_proposals")
        .unwrap();
    assert_eq!(read["status"], "checked");
}

#[tokio::test]
async fn a_key_is_told_nothing_of_a_waiting_proposal_in_attention() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    let seen_by_key = attention_of(&served, &key).await;
    assert!(
        seen_by_key["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["kind"] != "assistant_proposal"),
        "{seen_by_key}"
    );
    assert!(
        seen_by_key["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .all(|read| read["source"] != "assistant_proposals"),
        "{seen_by_key}"
    );
}

#[tokio::test]
async fn proposals_live_in_the_registry_so_a_second_gateway_lists_and_confirms_one() {
    let served = served_with_keys(AssistantConfig::default()).await;
    // A second gateway on the same Registry, as a second process would be.
    let (second, serving) = serve_gateway(
        &served.registry,
        &served.pages_dir,
        &served.denied,
        &served.setup,
    )
    .await;
    assert!(second.assistant().is_some());
    let (_, key) = proposing_key(&served).await;
    let before = mission_count(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);

    // The second gateway lists what the first kept, and its person confirms it there.
    let listed: Vec<Value> = reqwest::Client::new()
        .get(format!("{}/v1/user/assistant/proposals", serving.base))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["id"], id);
    let confirmed: Value = confirm_at(&served, &serving.base, &served.operator, &id)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(confirmed["status"], "done", "{confirmed}");
    assert_eq!(mission_count(&served).await, before + 1);
    // It is taken for both: the first gateway finds none, and the one audit is in the shared
    // Registry.
    assert_eq!(
        confirm_proposal(&served, &served.operator, &id)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert!(waiting(&served, &served.operator).await.is_empty());
    assert_eq!(audits(&served, "assistant.external.confirmed").len(), 1);
    serving.server.abort();
}

#[tokio::test]
async fn a_card_the_person_was_not_shown_answers_changed_and_runs_nothing() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let before = mission_count(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    let listed = waiting(&served, &served.operator).await;
    assert_eq!(listed[0]["digest"], card_digest(&served, &id));
    assert_eq!(listed[0]["rechecked"], true);

    // A tab that holds another card, or none, never confirms this one.
    let stale = confirm_with(&served.base, &served.operator, &id, "an older card").await;
    assert_eq!(stale.status(), StatusCode::OK);
    let stale: Value = stale.json().await.unwrap();
    assert_eq!(stale["status"], "changed", "{stale}");
    assert_eq!(stale["proposal"]["digest"], card_digest(&served, &id));
    assert_eq!(mission_count(&served).await, before);
    assert!(audits(&served, "assistant.external.confirmed").is_empty());

    // The body names the digest: none is refused.
    let none = reqwest::Client::new()
        .post(format!(
            "{}/v1/user/assistant/proposals/{id}/confirm",
            served.base
        ))
        .bearer_auth(&served.operator)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert!(none.status().is_client_error(), "{}", none.status());

    let right = confirm_proposal(&served, &served.operator, &id).await;
    assert_eq!(right.headers()["cache-control"], "no-store");
    let right: Value = right.json().await.unwrap();
    assert_eq!(right["status"], "done", "{right}");
    assert_eq!(mission_count(&served).await, before + 1);
}

#[tokio::test]
async fn the_proposal_the_withdrawal_and_the_cancel_are_audited() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (key_id, key) = proposing_key(&served).await;
    let first = proposed_id(&propose_mission(&served, &key, "A").await);
    proposed_id(&propose_mission(&served, &key, "B").await);
    let proposed = audits(&served, "assistant.external.proposed");
    assert_eq!(proposed.len(), 2);
    assert!(
        proposed[0]
            .target
            .starts_with(&format!("key={key_id} proposal-")),
        "{}",
        proposed[0].target
    );
    assert!(proposed[0].target.contains("propose_mission body=sha256:"));

    let cancelled = reqwest::Client::new()
        .delete(format!(
            "{}/v1/user/assistant/proposals/{first}",
            served.base
        ))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(cancelled.status(), StatusCode::OK);
    let cancelled = audits(&served, "assistant.external.cancelled");
    assert_eq!(cancelled.len(), 1);
    assert!(cancelled[0].target.contains(&first));

    let revoked = reqwest::Client::new()
        .delete(format!("{}/v1/user/keys/{key_id}", served.base))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    let withdrawn = audits(&served, "assistant.external.withdrawn");
    assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
    assert_eq!(
        withdrawn[0].target,
        format!("key={key_id} proposals=1 reports=0")
    );
}

#[tokio::test]
async fn a_proposal_that_cannot_be_audited_is_not_made() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let audit = served._directory.path().join("audit");
    std::fs::remove_dir_all(&audit).unwrap();
    std::fs::write(&audit, b"").unwrap();
    let refused = propose_mission(&served, &key, "Fix the build").await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(served.registry.factor_documents(FAMILY).unwrap().is_empty());
}

#[tokio::test]
async fn a_summary_with_a_line_break_is_refused_and_a_long_one_is_cut_in_attention() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let refused = propose_mission(&served, &key, "One\nTwo").await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text_of(&refused).contains("line break"), "{refused}");
    assert!(served.registry.factor_documents(FAMILY).unwrap().is_empty());

    let long = "x".repeat(900);
    proposed_id(&propose_mission(&served, &key, &long).await);
    let own = attention_of(&served, &served.operator).await;
    let item = own["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "assistant_proposal")
        .unwrap();
    let title = item["title"].as_str().unwrap();
    assert!(title.chars().count() < 400, "{}", title.chars().count());
    assert!(title.ends_with("(cut)"), "{title}");
}

#[tokio::test]
async fn a_tool_caller_is_not_told_of_a_waiting_proposal_in_attention() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    // The person's own request sees it; Moneypenny's tool, which runs under the person's
    // sign-in, and an outside assistant's session token do not.
    let own = attention_of(&served, &served.operator).await;
    assert!(
        own["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == "assistant_proposal")
    );

    let session: McpToken = mint_session(&served, &served.operator)
        .await
        .json()
        .await
        .unwrap();
    let by_session = external_tool(&served, &session.token, "attention", json!({})).await;
    assert_eq!(by_session["isError"], false, "{by_session}");
    assert!(
        !text_of(&by_session).contains("assistant_proposal"),
        "{by_session}"
    );
    let by_key = external_tool(&served, &key, "attention", json!({})).await;
    assert!(!text_of(&by_key).contains("assistant_proposal"), "{by_key}");

    let (_app, job) = accepted(&served, &served.operator, "What needs me?").await;
    let by_her = call_tool(&served, &job.mcp_token, "attention", json!({})).await;
    assert_eq!(by_her["isError"], false, "{by_her}");
    assert!(!text_of(&by_her).contains("assistant_proposal"), "{by_her}");
}

#[tokio::test]
async fn a_conversation_token_and_a_page_token_confirm_nothing() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    let (socket, ready) = open(&served, &served.operator).await;
    let conversation = ready["conversation"].as_str().unwrap().to_owned();
    let page: McpToken = reqwest::Client::new()
        .post(format!("{}/v1/user/assistant/mcp-tokens", served.base))
        .bearer_auth(&served.operator)
        .json(&json!({"conversation": conversation}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    drop(socket);
    let (_app, job) = accepted(&served, &served.operator, "Hello.").await;
    for token in [&job.mcp_token, &page.token] {
        assert_eq!(
            confirm_proposal(&served, token, &id).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            get_proposals(&served, token).await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(waiting(&served, &served.operator).await.len(), 1);
}

#[tokio::test]
async fn a_person_who_loses_assistant_external_loses_the_waiting_proposals() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    external_tool(
        &served,
        &key,
        "memory_write",
        json!({"title": "Tea", "text": "Prefers tea."}),
    )
    .await;
    served
        .denied
        .lock()
        .unwrap()
        .push("assistant.external@operator-007".to_owned());
    assert!(waiting(&served, &served.operator).await.is_empty());
    assert!(served.registry.factor_documents(FAMILY).unwrap().is_empty());
    assert_eq!(open_memory_proposals(&served), 0);
    assert_eq!(audits(&served, "assistant.external.withdrawn").len(), 1);
}

#[tokio::test]
async fn a_key_no_longer_scoped_for_what_a_card_comes_to_confirms_nothing() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (key_id, key) = proposing_key(&served).await;
    let before = mission_count(&served).await;
    let id = proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    let mut record = served.registry.api_key(&key_id).unwrap().unwrap();
    record
        .scopes
        .retain(|scope| !scope.starts_with("mission.create"));
    served.registry.put_api_key(&record).unwrap();
    let answer: Value = confirm_proposal(&served, &served.operator, &id)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(answer["status"], "failed", "{answer}");
    assert!(answer["result"].as_str().unwrap().contains("not scoped"));
    assert_eq!(mission_count(&served).await, before);
    assert_eq!(waiting(&served, &served.operator).await.len(), 1);
}

fn open_memory_proposals(served: &Served) -> usize {
    served
        .registry
        .reports(
            &ai6::directorates::registry::reports::ReportFilter::all()
                .in_state(ai6::directorates::registry::reports::ReportState::Open),
        )
        .unwrap()
        .iter()
        .filter(|report| {
            matches!(
                report.filer,
                ai6::directorates::registry::reports::ReportFiler::Outside { .. }
            )
        })
        .count()
}

#[tokio::test]
async fn memory_writes_are_filed_by_the_outside_assistant_and_only_in_the_persons_own_scope() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (key_id, key) = proposing_key(&served).await;
    let filed = external_tool(
        &served,
        &key,
        "memory_write",
        json!({"title": "Likes tea", "text": "Prefers tea."}),
    )
    .await;
    assert_eq!(filed["isError"], false, "{filed}");
    let own = ReportScope::Person("operator-007".to_owned());
    let held = served
        .registry
        .report_candidates(std::slice::from_ref(&own), &ReportQuery::default())
        .unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(
        held[0].filer,
        ai6::directorates::registry::reports::ReportFiler::Outside {
            person: "operator-007".to_owned(),
            origin: key_id.clone(),
        }
    );
    assert_eq!(held[0].updated_by, Some(format!("assistant:{key_id}")));
    assert_eq!(
        held[0].filer.source_key(),
        format!("outside:{key_id}"),
        "the Reports page names it as outside AI6"
    );

    // A shared scope is refused with a reason, and nothing is filed there.
    for scope in ["operation:G", "global"] {
        let refused = external_tool(
            &served,
            &key,
            "memory_write",
            json!({"title": "Shared", "text": "Everyone reads this.", "scope": scope}),
        )
        .await;
        assert_eq!(refused["isError"], true, "{scope}: {refused}");
        assert!(text_of(&refused).contains("own memory only"), "{refused}");
    }
    assert_eq!(open_memory_proposals(&served), 1);
}

#[tokio::test]
async fn flooding_memory_proposals_stops_at_the_cap_shared_with_the_other_proposals() {
    let served = served_with_keys(external_config(json!({"proposals": 3}))).await;
    let (_, key) = proposing_key(&served).await;
    proposed_id(&propose_mission(&served, &key, "One").await);
    for number in 0..2 {
        let filed = external_tool(
            &served,
            &key,
            "memory_write",
            json!({"title": format!("Memory {number}"), "text": "Something."}),
        )
        .await;
        assert_eq!(filed["isError"], false, "{filed}");
    }
    let refused = external_tool(
        &served,
        &key,
        "memory_write",
        json!({"title": "Memory 3", "text": "Something."}),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text_of(&refused).contains("3 proposals"), "{refused}");
    let refused = propose_mission(&served, &key, "Two").await;
    assert!(text_of(&refused).contains("3 proposals"), "{refused}");
    assert_eq!(open_memory_proposals(&served), 2);
}

#[tokio::test]
async fn revoking_the_key_or_ending_the_session_closes_its_memory_proposals() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (key_id, key) = proposing_key(&served).await;
    let (_, other) = proposing_key(&served).await;
    for token in [&key, &key, &other] {
        let filed = external_tool(
            &served,
            token,
            "memory_write",
            json!({"title": "A memory", "text": "Something."}),
        )
        .await;
        assert_eq!(filed["isError"], false, "{filed}");
    }
    let session: McpToken = mint_session(&served, &served.operator)
        .await
        .json()
        .await
        .unwrap();
    external_tool(
        &served,
        &session.token,
        "memory_write",
        json!({"title": "From a session", "text": "Something."}),
    )
    .await;
    assert_eq!(open_memory_proposals(&served), 4);

    let revoked = reqwest::Client::new()
        .delete(format!("{}/v1/user/keys/{key_id}", served.base))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    assert_eq!(
        open_memory_proposals(&served),
        2,
        "only the other key's and the session's"
    );

    let withdrawn = reqwest::Client::new()
        .delete(format!(
            "{}/v1/user/assistant/mcp-tokens/{}",
            served.base, session.id
        ))
        .bearer_auth(&served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(withdrawn.status(), StatusCode::OK);
    waiting(&served, &served.operator).await;
    assert_eq!(open_memory_proposals(&served), 1);
    let audited = audits(&served, "assistant.external.withdrawn");
    assert!(
        audited
            .iter()
            .any(|record| record.target == format!("key={key_id} proposals=0 reports=2")),
        "{audited:?}"
    );
}

#[tokio::test]
async fn a_key_may_not_propose_what_only_a_sign_in_may_do_and_a_session_token_may() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let (spare_id, _) = proposing_key(&served).await;
    for (tool, arguments) in [
        ("propose_key_revoke", json!({"id": spare_id})),
        ("propose_agent_link_revoke", json!({"link_id": "l1"})),
        ("propose_agent_link_accept", json!({"link_id": "l1"})),
        ("propose_oo_preferences", json!({"body": {}})),
    ] {
        let refused = external_tool(&served, &key, tool, arguments).await;
        assert_eq!(refused["isError"], true, "{tool}: {refused}");
        assert!(
            text_of(&refused).contains("refuses a key"),
            "{tool}: {refused}"
        );
    }
    assert!(served.registry.factor_documents(FAMILY).unwrap().is_empty());

    let session: McpToken = mint_session(&served, &served.operator)
        .await
        .json()
        .await
        .unwrap();
    let proposed = external_tool(
        &served,
        &session.token,
        "propose_key_revoke",
        json!({"id": spare_id}),
    )
    .await;
    assert_eq!(proposed["isError"], false, "{proposed}");
    // And the person's own Confirm revokes the key.
    let id = proposed_id(&proposed);
    let confirmed: Value = confirm_proposal(&served, &served.operator, &id)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(confirmed["status"], "done", "{confirmed}");
}

#[test]
fn every_tool_whose_route_decides_for_itself_is_one_a_key_may_not_propose() {
    use super::super::actions::{ROUTE_DECIDES, write_tools};
    use super::super::proposals::SIGN_IN_ONLY;
    for (name, input) in [
        ("propose_key_revoke", json!({"id": "k"})),
        ("propose_agent_link_revoke", json!({"link_id": "l"})),
        ("propose_oo_preferences", json!({"body": {}})),
    ] {
        let tool = write_tools().iter().find(|tool| tool.name == name).unwrap();
        assert!(SIGN_IN_ONLY.contains(&name));
        let draft = tool.draft(&input, "p", None).unwrap();
        assert_eq!(draft.action, ROUTE_DECIDES, "{name}");
    }
    // Accepting a link checks `assistant.own_agent`, and its route takes the sign-in too.
    assert!(SIGN_IN_ONLY.contains(&"propose_agent_link_accept"));
}

#[tokio::test]
async fn a_bulk_delete_is_changed_when_any_of_its_missions_moved() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = make_key(
        &served,
        &served.operator,
        &[EXTERNAL, "mission.read@operation:G"],
    )
    .await;
    let admin_key = make_key(
        &served,
        &served.admin,
        &[
            EXTERNAL,
            "mission.read@operation:G",
            "mission.delete@operation:G",
        ],
    )
    .await
    .1;
    let _ = key;
    run_in_state(&served, "mission-a", "run-a", "working").await;
    run_in_state(&served, "mission-b", "run-b", "working").await;
    let id = proposed_id(
        &external_tool(
            &served,
            &admin_key,
            "propose_mission_delete",
            json!({"operation_id": "G", "mission_ids": ["mission-a", "mission-b"]}),
        )
        .await,
    );
    let moved = reqwest::Client::new()
        .post(format!("{}/v1/station/runs/run-b/lifecycle/2", served.base))
        .bearer_auth(STATION_TOKEN)
        .json(&json!({"operation_id": "G", "mission_id": "mission-b", "state": "done"}))
        .send()
        .await
        .unwrap();
    assert_eq!(moved.status(), StatusCode::ACCEPTED);
    let first: Value = confirm_proposal(&served, &served.admin, &id)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(first["status"], "changed", "{first}");
    assert!(audits(&served, "assistant.external.confirmed").is_empty());
}

#[tokio::test]
async fn a_backfill_acts_on_no_mission_and_a_kind_with_no_read_says_it_is_not_rechecked() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    let backfill = external_tool(
        &served,
        &key,
        "propose_mission_backfill",
        json!({"operation_id": "G"}),
    )
    .await;
    // Its path is no Mission named backfill: the preview needs no such Mission to exist.
    let id = proposed_id(&backfill);
    let listed = waiting(&served, &served.operator).await;
    assert_eq!(listed[0]["rechecked"], true);
    let answer: Value = confirm_proposal(&served, &served.operator, &id)
        .await
        .json()
        .await
        .unwrap();
    assert_ne!(answer["status"], "changed", "{answer}");

    // A kind with no read is compared as shown, and the card says so.
    let (spare_id, _) = proposing_key(&served).await;
    let session: McpToken = mint_session(&served, &served.operator)
        .await
        .json()
        .await
        .unwrap();
    let revoke = external_tool(
        &served,
        &session.token,
        "propose_key_revoke",
        json!({"id": spare_id}),
    )
    .await;
    proposed_id(&revoke);
    let listed = waiting(&served, &served.operator).await;
    let item = listed
        .iter()
        .find(|item| item["card"]["tool"] == "propose_key_revoke")
        .unwrap();
    assert_eq!(item["rechecked"], false, "{item}");
}

#[tokio::test]
async fn a_session_proposal_ends_with_its_sign_in_on_a_gateway_that_never_held_the_token() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (second, serving) = serve_gateway(
        &served.registry,
        &served.pages_dir,
        &served.denied,
        &served.setup,
    )
    .await;
    assert!(second.assistant().is_some());
    let session: McpToken = mint_session(&served, &served.operator)
        .await
        .json()
        .await
        .unwrap();
    proposed_id(&propose_mission(&served, &session.token, "Fix the build").await);
    let list_at_second = |bearer: String| {
        let base = serving.base.clone();
        async move {
            reqwest::Client::new()
                .get(format!("{base}/v1/user/assistant/proposals"))
                .bearer_auth(bearer)
                .send()
                .await
                .unwrap()
                .json::<Vec<Value>>()
                .await
                .unwrap()
        }
    };
    assert_eq!(list_at_second(served.operator.clone()).await.len(), 1);
    // The sign-in the token was made with ends: the second gateway, which holds no session
    // tokens, asks the Registry and withdraws it.
    served
        .registry
        .revoke_person_logins("operator-007", &[])
        .unwrap();
    let fresh = fresh_sign_in(&served, "operator-007").await;
    assert!(list_at_second(fresh).await.is_empty());
    assert!(served.registry.factor_documents(FAMILY).unwrap().is_empty());
    serving.server.abort();
}

#[tokio::test]
async fn a_registry_that_cannot_say_whether_the_key_stands_shows_nothing_of_its_proposals() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = proposing_key(&served).await;
    proposed_id(&propose_mission(&served, &key, "Fix the build").await);
    assert_eq!(waiting(&served, &served.operator).await.len(), 1);
    // The keys' directory becomes a file: reading a key fails, which is not "it stands".
    let keys = served._directory.path().join("api-keys");
    std::fs::rename(&keys, served._directory.path().join("api-keys-held")).unwrap();
    std::fs::write(&keys, b"").unwrap();
    assert!(waiting(&served, &served.operator).await.is_empty());
}
