//! How a Mission was queued: the provenance of one the person confirmed from a proposal of
//! Moneypenny's or of an assistant outside AI6, what no client can forge, and the `mine` and
//! `via` filters that read it.

use ai6::directorates::m::mission::MissionState;
use ai6::{Origin, Provenance};

use super::external::{EXTERNAL, external_tool, make_key, mint_session, served_with_keys, text_of};
use super::outside_proposals::{
    confirm_proposal, fresh_sign_in, propose_mission, proposed_id, proposing_key,
};
use super::*;

/// The provenance the Registry kept for the queued Mission titled `title` in Operation
/// `operation`.
fn provenance_of(served: &Served, operation: &str, title: &str) -> Option<Provenance> {
    served
        .registry
        .list_new()
        .unwrap()
        .into_iter()
        .find(|brief| brief.title == title && brief.operation.as_deref() == Some(operation))
        .unwrap_or_else(|| panic!("no queued Mission titled {title:?} in {operation}"))
        .provenance
}

/// The IDs of the Missions `GET /v1/missions` lists for `query` as `bearer`.
async fn listed(served: &Served, bearer: &str, query: &str) -> Vec<String> {
    let response = reqwest::Client::new()
        .get(format!("{}/v1/missions?{query}", served.base))
        .bearer_auth(bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{query}");
    let missions: Vec<Value> = response.json().await.unwrap();
    let mut ids: Vec<String> = missions
        .iter()
        .map(|mission| mission["mission_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

/// The Mission a title names, by ID.
fn id_of(served: &Served, title: &str) -> String {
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

/// The operator's conversation, its Mission proposal confirmed: the conversation's ID and the
/// proposal's.
async fn queued_by_her(served: &Served, title: &str) -> (String, String) {
    let (mut app, job) = accepted(served, &served.operator, "Queue a Mission.").await;
    let proposed = call_tool(
        served,
        &job.mcp_token,
        "propose_mission",
        json!({"operation_id": "G", "title": title, "prompt": "Make CI green."}),
    )
    .await;
    assert_eq!(proposed["isError"], false, "{proposed}");
    let frames = finish(served, &mut app, &job).await;
    let id = proposal_of(&frames)["id"].as_str().unwrap().to_owned();
    app.send(WsMessage::Text(
        json!({"type": "confirm", "proposal": id})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let frames = receive_until(&mut app, |frame| {
        frame["type"] == "proposal"
            && ["done", "failed"].contains(&frame["proposal"]["status"].as_str().unwrap_or(""))
    })
    .await;
    assert_eq!(proposal_of(&frames)["status"], "done", "{frames:?}");
    (job.conversation_id, id)
}

/// A Mission typed by the operator, through the route the app uses.
async fn typed(served: &Served, title: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{}/v1/user/operations/G/missions", served.base))
        .bearer_auth(&served.operator)
        .json(&json!({"title": title, "prompt": "Do it."}))
        .send()
        .await
        .unwrap()
}

/// A Mission queued by an outside assistant's key and confirmed by the person: the key's ID and
/// the proposal's.
async fn queued_by_key(served: &Served, title: &str) -> (String, String) {
    let (key_id, key) = proposing_key(served).await;
    let id = proposed_id(&propose_mission(served, &key, title).await);
    let fresh = fresh_sign_in(served, "operator-007").await;
    let confirmed = confirm_proposal(served, &fresh, &id).await;
    assert_eq!(confirmed.status(), StatusCode::OK);
    let confirmed: Value = confirmed.json().await.unwrap();
    assert_eq!(confirmed["status"], "done", "{confirmed}");
    (key_id, id)
}

#[tokio::test]
async fn a_mission_she_queued_says_so_and_names_the_conversation_and_the_proposal() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (conversation, proposal) = queued_by_her(&served, "Hers").await;
    let provenance = provenance_of(&served, "G", "Hers").expect("a provenance");
    assert_eq!(provenance.origin, Origin::Operator);
    assert_eq!(provenance.principal.as_deref(), Some("operator-007"));
    assert_eq!(
        provenance.reference.as_deref(),
        Some(format!("moneypenny:{conversation}:{proposal}").as_str())
    );
}

#[tokio::test]
async fn a_mission_an_outside_assistant_proposed_says_so_with_its_key_or_session() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (key_id, proposal) = queued_by_key(&served, "Keyed").await;
    let provenance = provenance_of(&served, "G", "Keyed").expect("a provenance");
    assert_eq!(provenance.origin, Origin::Operator);
    assert_eq!(provenance.principal.as_deref(), Some("operator-007"));
    assert_eq!(
        provenance.reference.as_deref(),
        Some(format!("assistant:{key_id}:{proposal}").as_str())
    );

    // A session token of the person is named as it is by its ID.
    let minted: Value = mint_session(&served, &served.operator)
        .await
        .json()
        .await
        .unwrap();
    let (session, token) = (
        minted["id"].as_str().unwrap().to_owned(),
        minted["token"].as_str().unwrap().to_owned(),
    );
    let id = proposed_id(&propose_mission(&served, &token, "Sessioned").await);
    let fresh = fresh_sign_in(&served, "operator-007").await;
    assert_eq!(
        confirm_proposal(&served, &fresh, &id).await.status(),
        StatusCode::OK
    );
    let provenance = provenance_of(&served, "G", "Sessioned").expect("a provenance");
    assert_eq!(
        provenance.reference.as_deref(),
        Some(format!("assistant:{session}:{id}").as_str())
    );
}

#[tokio::test]
async fn a_mission_the_person_typed_has_no_reference() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let created = typed(&served, "Typed").await;
    assert_eq!(created.status(), StatusCode::ACCEPTED);
    let provenance = provenance_of(&served, "G", "Typed").expect("a provenance");
    assert_eq!(provenance.origin, Origin::Operator);
    assert_eq!(provenance.principal.as_deref(), Some("operator-007"));
    assert_eq!(provenance.reference, None);
}

#[tokio::test]
async fn no_client_can_forge_the_mark_in_a_body_a_header_or_a_name() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/user/operations/G/missions", served.base);
    // The create takes no `reference` or `provenance`: a body carrying one is refused whole.
    for forged in [
        json!({"title": "F1", "prompt": "p", "reference": "assistant:k:p"}),
        json!({"title": "F2", "prompt": "p", "provenance": {"reference": "moneypenny:c:p"}}),
        json!({"title": "F3", "prompt": "p", "via": "assistant"}),
    ] {
        let refused = client
            .post(&url)
            .bearer_auth(&served.operator)
            .json(&forged)
            .send()
            .await
            .unwrap();
        assert!(
            refused.status().is_client_error(),
            "{forged}: {}",
            refused.status()
        );
    }
    assert!(
        served
            .registry
            .filed_briefs("G", 100)
            .unwrap()
            .iter()
            .all(|filed| !filed.brief.title.starts_with('F')),
        "a refused create queued something"
    );
    // A header, a tag, a title and a handle that spell the mark are only text.
    let spelled = client
        .post(&url)
        .bearer_auth(&served.operator)
        .header("x-ai6-queued-through", "assistant:k:p")
        .header("x-ai6-tool-call", "1")
        .json(&json!({
            "title": "assistant:k:p", "prompt": "moneypenny:c:p",
            "tags": ["assistant:k:p", "moneypenny:c:p"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(spelled.status(), StatusCode::ACCEPTED);
    let provenance = provenance_of(&served, "G", "assistant:k:p").expect("a provenance");
    assert_eq!(provenance.reference, None);
    for via in ["assistant", "moneypenny"] {
        assert!(
            !listed(&served, &served.operator, &format!("operation=G&via={via}"))
                .await
                .contains(&id_of(&served, "assistant:k:p")),
            "{via}"
        );
    }
}

#[tokio::test]
async fn via_lists_only_what_came_through_that_door_and_mine_only_the_callers() {
    let served = served_with_keys(AssistantConfig::default()).await;
    assert_eq!(typed(&served, "Typed").await.status(), StatusCode::ACCEPTED);
    queued_by_her(&served, "Hers").await;
    queued_by_key(&served, "Keyed").await;
    let (typed_id, hers, keyed) = (
        id_of(&served, "Typed"),
        id_of(&served, "Hers"),
        id_of(&served, "Keyed"),
    );

    let operator = &served.operator;
    let sorted = |mut ids: Vec<&String>| {
        ids.sort();
        ids.into_iter().cloned().collect::<Vec<_>>()
    };
    assert_eq!(
        listed(&served, operator, "operation=G&via=assistant").await,
        vec![keyed.clone()]
    );
    assert_eq!(
        listed(&served, operator, "operation=G&via=moneypenny").await,
        vec![hers.clone()]
    );
    let mine = listed(&served, operator, "operation=G&mine=true").await;
    for own in [&typed_id, &hers, &keyed] {
        assert!(mine.contains(own), "{own} is not in {mine:?}");
    }
    assert!(
        !mine.contains(&"mission-g".to_owned()),
        "a Mission nobody here asked for is not mine"
    );
    assert_eq!(
        listed(&served, operator, "operation=G&mine=true&via=assistant").await,
        vec![keyed.clone()]
    );
    // Without a filter the board lists them all.
    let all = listed(&served, operator, "operation=G").await;
    assert_eq!(
        sorted(vec![&typed_id, &hers, &keyed, &"mission-g".to_owned()]),
        all
    );
    // Another person reads them too, and none is theirs.
    assert!(
        listed(&served, &served.viewer, "operation=G&mine=true")
            .await
            .is_empty()
    );
    assert_eq!(
        listed(&served, &served.viewer, "operation=G&via=assistant").await,
        [keyed]
    );
    // An unknown door is a bad request, not a silent everything.
    let refused = reqwest::Client::new()
        .get(format!("{}/v1/missions?via=other", served.base))
        .bearer_auth(operator)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
}

/// Files a Mission of `operation` for `principal` as the gateway files one from a confirmed
/// proposal of an outside assistant.
fn file_queued(served: &Served, operation: &str, title: &str, principal: &str) -> String {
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
        Provenance::new(Origin::Operator, &brief, "universal-exports", 1)
            .principal(principal)
            .reference(format!("assistant:key:{title}")),
    );
    served.registry.submit_brief(&brief).unwrap();
    brief.key()
}

#[tokio::test]
async fn a_key_narrowed_to_one_operation_filters_only_what_it_may_read() {
    let served = served_with_keys(AssistantConfig::default()).await;
    // The administrator reads every Operation; a key of theirs narrowed to G reads only G.
    let in_g = file_queued(&served, "G", "In G", "admin-007");
    let in_l = file_queued(&served, "L", "In L", "admin-007");
    // The Missions page, which the tool filters as, lists a Mission once it has a Run.
    for (mission, operation) in [(&in_g, "G"), (&in_l, "L")] {
        let opened = served
            .registry
            .open_run(
                ai6::NewRun::builder(format!("run-of-{mission}"), mission, "worker")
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
                ai6::RunUpdate::default()
                    .result(ai6::RunResult::new(MissionState::Working))
                    .status(ai6::RunStatus::Active),
            )
            .unwrap();
    }
    let (_, key) = make_key(
        &served,
        &served.admin,
        &[EXTERNAL, "mission.read@operation:G"],
    )
    .await;

    let by_person = listed(&served, &served.admin, "via=assistant").await;
    assert!(
        by_person.contains(&in_g) && by_person.contains(&in_l),
        "{by_person:?}"
    );
    assert_eq!(
        listed(&served, &key, "via=assistant").await,
        vec![in_g.clone()]
    );
    assert_eq!(
        listed(&served, &key, "via=assistant&mine=true").await,
        vec![in_g.clone()]
    );
    // The tool says the same, under the same narrowing.
    let told = external_tool(&served, &key, "missions", json!({"via": "assistant"})).await;
    assert_eq!(told["isError"], false, "{told}");
    let text = text_of(&told);
    assert!(text.contains(&in_g) && !text.contains(&in_l), "{text}");
}

#[tokio::test]
async fn a_brief_another_source_wrote_never_counts_as_queued_through_an_assistant() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let entered = served
        .registry
        .allot_mission_id(&ai6::MissionEntry::person(Some("G")))
        .unwrap();
    // A Source item spelling the mark, and a trial brief that is the gateway's own but not an
    // operator's, are named by others.
    for (title, origin, source) in [
        ("Item", Origin::Source, "github"),
        ("Trial", Origin::Operator, "ai6-trial"),
    ] {
        let mut brief: ai6::Brief = serde_json::from_value(json!({
            "title": title, "id": format!("{title}-{}", entered.mission_id),
            "operation": "G", "source": source,
        }))
        .unwrap();
        brief.provenance = Some(
            Provenance::new(origin, &brief, "universal-exports", 1)
                .principal("operator-007")
                .reference("assistant:k:p"),
        );
        served.registry.submit_brief(&brief).unwrap();
    }
    assert!(
        listed(&served, &served.operator, "operation=G&via=assistant")
            .await
            .is_empty()
    );
}

/// Publishes the brief of a live Mission `mission` of G that was queued by `principal` through
/// the key or conversation named in `reference`.
async fn published_with(served: &Served, mission: &str, principal: &str, reference: &str) {
    let (operation, mission_id, run) = (
        ai6_diptel::OperationId::new("G").unwrap(),
        ai6_diptel::MissionId::new(mission).unwrap(),
        ai6_diptel::RunId::new(format!("run-{mission}")).unwrap(),
    );
    let brief: ai6::Brief = serde_json::from_value(json!({
        "title": mission, "id": mission, "operation": "G", "source": "universal-exports",
    }))
    .unwrap();
    served
        .gateway
        .register_run(STATION_TOKEN, operation.clone(), mission_id.clone(), run)
        .await
        .unwrap();
    served
        .gateway
        .publish_mission_brief(
            STATION_TOKEN,
            operation,
            mission_id,
            crate::LaunchManifest {
                name: None,
                prompt: "Do it.".to_owned(),
                agent_id: None,
                role_id: None,
                handler_provider: "claude".to_owned(),
                terminal_provider: "pty".to_owned(),
                working_directory: "/work".to_owned(),
                model: None,
                effort: None,
                environment_keys: Vec::new(),
                station_id: "worker".to_owned(),
                theater_id: None,
                mode: ai6::ExecutionMode::Field,
                provenance: Some(
                    Provenance::new(Origin::Operator, &brief, "universal-exports", 1)
                        .principal(principal)
                        .reference(reference),
                ),
            },
        )
        .await
        .unwrap();
}

async fn reference_seen(served: &Served, bearer: &str, path: &str, list: bool) -> Value {
    let response = reqwest::Client::new()
        .get(format!("{}{path}", served.base))
        .bearer_auth(bearer)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    let body: Value = response.json().await.unwrap();
    if list {
        body.as_array()
            .unwrap()
            .iter()
            .find(|mission| mission["mission_id"] == "m-theirs")
            .unwrap()["brief"]["provenance"]["reference"]
            .clone()
    } else {
        body["brief"]["provenance"]["reference"].clone()
    }
}

#[tokio::test]
async fn another_persons_key_or_conversation_is_not_shown_only_the_door() {
    let served = served_with_keys(AssistantConfig::default()).await;
    published_with(
        &served,
        "m-theirs",
        "operator-007",
        "assistant:key-ABC:proposal-1",
    )
    .await;
    published_with(
        &served,
        "m-hers",
        "operator-007",
        "moneypenny:conv-XYZ:proposal-2",
    )
    .await;
    let list = "/v1/missions?operation=G";
    let detail = "/v1/operations/G/missions/m-theirs";
    // The person who asked sees the whole reference.
    assert_eq!(
        reference_seen(&served, &served.operator, list, true).await,
        "assistant:key-ABC:proposal-1"
    );
    assert_eq!(
        reference_seen(&served, &served.operator, detail, false).await,
        "assistant:key-ABC:proposal-1"
    );
    // Someone else who may read the Mission sees the door and nothing behind it.
    assert_eq!(
        reference_seen(&served, &served.viewer, list, true).await,
        "assistant:"
    );
    assert_eq!(
        reference_seen(&served, &served.viewer, detail, false).await,
        "assistant:"
    );
    let hers = reqwest::Client::new()
        .get(format!("{}/v1/operations/G/missions/m-hers", served.base))
        .bearer_auth(&served.viewer)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(hers["brief"]["provenance"]["reference"], "moneypenny:");
    assert!(!hers.to_string().contains("conv-XYZ"), "{hers}");
    // The document of the Mission says no more.
    let key = super::brief::file_queued(&served, "G", "Doc", "operator-007", 5.0);
    published_with(
        &served,
        &key,
        "operator-007",
        "assistant:key-DOC:proposal-3",
    )
    .await;
    let document_of = |bearer: String| {
        let (base, key) = (served.base.clone(), key.clone());
        async move {
            let response = reqwest::Client::new()
                .get(format!("{base}/v1/user/operations/G/missions/{key}/brief"))
                .bearer_auth(bearer)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            response.text().await.unwrap()
        }
    };
    assert!(
        document_of(served.operator.clone())
            .await
            .contains("key-DOC")
    );
    let seen = document_of(served.viewer.clone()).await;
    assert!(
        !seen.contains("key-DOC") && seen.contains("assistant:"),
        "{seen}"
    );
}
