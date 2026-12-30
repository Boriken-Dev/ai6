//! Missions numbered by their ticket: a follow-up takes its item's handle and the next follow-up
//! number, and a Mission created with its issue waits for the issue to be numbered by it.

use ai6::directorates::registry::backend::*;
use ai6::directorates::registry::mission_issues::{LinkRelation, ProposalState};
use ai6::{Origin, SourceItem};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::controls::tests::{Served, served_with};

/// The operator may create Missions and issues; the viewer may create Missions only.
const ROLES: &str = r#"
    [role.creator]
    actions = ["mission.read", "mission.create"]

    [role.worker]
    actions = ["mission.read", "mission.create", "issue.create"]

    [[rule]]
    subject = "person:viewer-007"
    scope = "operation:G"
    role = "creator"

    [[rule]]
    subject = "person:operator-007"
    scope = "operation:G"
    role = "worker"
"#;

async fn create(served: &Served, token: &str, body: Value) -> (StatusCode, Value) {
    let response = reqwest::Client::new()
        .post(format!("{}/v1/user/operations/G/missions", served.base))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

/// Ticket `o/r#31` of the Operation's `gh` instance, polled: Mission `G-gh-31`.
fn polled_ticket(served: &Served) {
    let item = SourceItem {
        id: "o/r#31".to_owned(),
        title: "The build fails".to_owned(),
        body: "It broke.".to_owned(),
        url: None,
        labels: Vec::new(),
        author: None,
        updated: "2026-11-05T00:00:00Z".to_owned(),
        code: Some("31".to_owned()),
        code_tag: Some("gh".to_owned()),
        event: None,
    };
    served
        .registry
        .ingest_source_item("G", "gh", &item, "hq")
        .unwrap();
    assert_eq!(
        served.registry.list_new().unwrap()[0].shown_handle(),
        "G-gh-31"
    );
}

#[tokio::test]
async fn follow_ups_are_numbered_by_their_ticket_and_linked_to_it() {
    let served = served_with(ROLES).await;
    polled_ticket(&served);
    let follow_up = json!({
        "title": "Add the regression test", "prompt": "Cover the fix.",
        "issue": { "tracker": "gh", "item": "o/r#31" },
    });
    let mut handles = Vec::new();
    for _ in 0..2 {
        let (status, created) = create(&served, &served.operator, follow_up.clone()).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{created}");
        handles.push(created["handle"].as_str().unwrap().to_owned());
        let mission = created["mission_id"].as_str().unwrap();
        let links = served.registry.issue_links(mission).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(
            (
                links[0].tracker.as_str(),
                links[0].item.as_str(),
                links[0].relation
            ),
            ("gh", "o/r#31", LinkRelation::Related)
        );
        assert_eq!(links[0].linked_by, "person:operator-007");
        let queued = served
            .registry
            .list_new()
            .unwrap()
            .into_iter()
            .find(|brief| brief.key() == mission)
            .expect("the follow-up is queued");
        assert_eq!(
            queued
                .data
                .follow_up
                .as_ref()
                .map(|follow| follow.item.as_str()),
            Some("o/r#31")
        );
        assert_eq!(
            queued.provenance.unwrap().origin,
            Origin::Operator,
            "a person's brief"
        );
    }
    assert_eq!(handles, ["G-gh-31-2", "G-gh-31-3"]);

    let (status, refused) = create(
        &served,
        &served.operator,
        json!({
            "title": "Elsewhere", "prompt": "Work.",
            "issue": { "tracker": "gh", "item": "o/r#99" },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        refused
            .to_string()
            .contains("has no Mission in Operation G"),
        "{refused}"
    );
    let (status, _) = create(
        &served,
        &served.operator,
        json!({
            "title": "Both", "prompt": "Work.",
            "issue": { "tracker": "gh", "item": "o/r#31" },
            "create_issue": { "tracker": "gh" },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_mission_created_with_its_issue_waits_for_it_and_needs_issue_create() {
    let served = served_with(ROLES).await;
    let asked = json!({
        "title": "Fix the login page", "prompt": "It times out.", "agent_id": "007",
        "create_issue": { "tracker": "gh" },
    });
    let (status, _) = create(&served, &served.viewer, asked.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "issue.create is needed");
    assert!(served.registry.issue_proposals(None).unwrap().is_empty());

    let (status, created) = create(&served, &served.operator, asked).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{created}");
    assert_eq!(created["state"], "awaiting_issue");
    assert!(created.get("mission_id").is_none() && created.get("handle").is_none());
    let proposal = served
        .registry
        .issue_proposal(created["proposal"].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(proposal.state, ProposalState::Approved);
    assert_eq!(proposal.proposer, "person:operator-007");
    let spec = &proposal.specs[0];
    assert_eq!(
        (spec.tracker.as_str(), spec.title.as_str()),
        ("gh", "Fix the login page")
    );
    let brief = spec
        .mission
        .as_ref()
        .expect("the issue carries its Mission");
    assert_eq!(brief.title, "Fix the login page");
    assert_eq!(brief.agent.as_deref(), Some("007"));
    assert!(
        brief.mission_id.is_none(),
        "numbered only once the issue exists"
    );
    let provenance = brief.provenance.as_ref().unwrap();
    assert_eq!(
        (provenance.origin, provenance.principal.as_deref()),
        (Origin::Operator, Some("operator-007"))
    );
    assert!(served.registry.list_new().unwrap().is_empty());
}

#[tokio::test]
async fn a_mission_is_created_with_the_deliverables_it_owes_or_refused_for_a_malformed_one() {
    let served = served_with(ROLES).await;
    let (status, created) = create(
        &served,
        &served.operator,
        json!({
            "title": "Ship it", "prompt": "Push the branch.",
            "deliverables": ["branch", "file:docs/report.md"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{created}");
    let queued = served
        .registry
        .list_new()
        .unwrap()
        .into_iter()
        .find(|brief| brief.key() == created["mission_id"].as_str().unwrap())
        .expect("queued");
    let owed = ai6::directorates::m::deliverables::declared(&[], &queued.data).unwrap();
    assert_eq!(
        owed.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["branch", "file:docs/report.md"]
    );

    for bad in [json!(["tag:v1"]), json!(["file"]), json!([""])] {
        let (status, refused) = create(
            &served,
            &served.operator,
            json!({ "title": "Ship it", "prompt": "Push.", "deliverables": bad }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    }
}

#[tokio::test]
async fn a_requested_handle_is_taken_and_a_taken_or_malformed_one_is_refused() {
    let served = served_with(ROLES).await;
    let asking = |handle: &str| json!({"title": "Retake", "prompt": "Again.", "handle": handle});

    let (status, created) = create(&served, &served.operator, asking("G-retake-31")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{created}");
    assert_eq!(created["handle"], "G-retake-31");
    let queued = served.registry.list_new().unwrap();
    assert_eq!(queued[0].shown_handle(), "G-retake-31");
    assert_eq!(queued[0].key(), created["mission_id"].as_str().unwrap());

    // The Operation's counter is untouched by a handle chosen by hand.
    let (_, numbered) = create(
        &served,
        &served.operator,
        json!({"title": "Next", "prompt": "Go."}),
    )
    .await;
    assert_eq!(numbered["handle"], "G-1");

    for taken in ["G-retake-31", "g-RETAKE-31", "G-1"] {
        let (status, refused) = create(&served, &served.operator, asking(taken)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{taken}: {refused}");
    }
    for malformed in ["", "a b", "-lead", "a.b"] {
        let (status, refused) = create(&served, &served.operator, asking(malformed)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{malformed:?}: {refused}");
    }
    // A Mission numbered by its ticket cannot also choose its handle.
    let (status, _) = create(
        &served,
        &served.operator,
        json!({
            "title": "Both", "prompt": "No.", "handle": "G-both",
            "create_issue": { "tracker": "gh" },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(served.registry.list_new().unwrap().len(), 2);
}

/// The creator in `ROLES` may also read the loadout catalog; the viewer may not.
const LOADOUT_ROLES: &str = r#"
    [role.loadout-reader]
    actions = ["config.read"]

    [[rule]]
    subject = "person:operator-007"
    scope = "config:loadout"
    role = "loadout-reader"
"#;

#[tokio::test]
async fn a_mission_asks_for_loadouts_its_person_may_read_and_its_role_accepts() {
    use std::sync::Arc;

    use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

    let config = crate::controls::tests::CaseDir::new();
    let source = Arc::new(
        SqlProvider::open(&format!(
            "sqlite:{}",
            config.path().join("config.db").display()
        ))
        .unwrap(),
    );
    let put = |record, key: &str, value| {
        source
            .put(record, &ConfigScope::Global, key, &crate::rec(value))
            .unwrap();
    };
    put(ConfigRecord::Operation, "G", json!({}));
    put(
        ConfigRecord::Role,
        "picky",
        json!({"purpose": "p", "policy": "x", "loadouts": ["read-only"]}),
    );
    put(
        ConfigRecord::Role,
        "open",
        json!({"purpose": "p", "policy": "x"}),
    );
    let served = crate::controls::tests::served_with_roster(
        &format!("{ROLES}{LOADOUT_ROLES}"),
        Some(source.clone()),
    )
    .await;
    let asking = |role: &str, loadout: &str| json!({"title": "Review", "prompt": "Read it.", "role": role, "loadouts": [loadout]});

    // A person who may not read the catalog may not name from it.
    let (status, refused) = create(&served, &served.viewer, asking("open", "read-only")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert!(refused.to_string().contains("config:loadout"), "{refused}");

    // One who may, names it, and the brief carries it for the Station.
    let (status, created) = create(&served, &served.operator, asking("picky", "read-only")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{created}");
    let queued = served
        .registry
        .list_new()
        .unwrap()
        .into_iter()
        .find(|brief| brief.key() == created["mission_id"].as_str().unwrap())
        .expect("queued");
    assert_eq!(queued.data.loadouts, Some(vec!["read-only".to_owned()]));
    assert_eq!(
        queued.data.assigned_loadouts, None,
        "a request, not an assignment"
    );

    // Several are asked in the order listed, and one the role does not accept refuses the list.
    let both = |role: &str, list: &[&str]| json!({"title": "Review", "prompt": "Read it.", "role": role, "loadouts": list});
    let (status, created) = create(
        &served,
        &served.operator,
        both("picky", &["read-only", "read-only"]),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{created}");
    let (status, refused) = create(
        &served,
        &served.operator,
        both("picky", &["read-only", "wide"]),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(refused.to_string().contains("wide"), "{refused}");

    // A role that lists what it accepts refuses another entry, naming the role at the mint.
    let (status, refused) = create(&served, &served.operator, asking("picky", "wide")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        refused.to_string().contains("picky") && refused.to_string().contains("wide"),
        "{refused}"
    );
    let (status, created) = create(&served, &served.operator, asking("open", "wide")).await;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "a role that lists none accepts any: {created}"
    );

    // A Mission that names none carries none, and a blank name is no name.
    let (status, created) = create(
        &served,
        &served.operator,
        json!({"title": "Plain", "prompt": "Do it."}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{created}");
    let (status, _) = create(&served, &served.operator, asking("open", " ")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn who_may_file_a_mission_names_the_loadouts_open_to_its_operation_and_no_other() {
    use std::sync::Arc;

    use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

    let config = crate::controls::tests::CaseDir::new();
    let source = Arc::new(
        SqlProvider::open(&format!(
            "sqlite:{}",
            config.path().join("config.db").display()
        ))
        .unwrap(),
    );
    // Together: an MCP server alone is no catalog, and a loadout is read beside what it names.
    let records = [
        (ConfigRecord::Operation, "G", json!({})),
        (ConfigRecord::Operation, "L", json!({})),
        (
            ConfigRecord::Mcp,
            "files",
            json!({"command": ["serve-files"]}),
        ),
        (ConfigRecord::Secret, "forge", json!({"operations": ["G"]})),
        (
            ConfigRecord::Loadout,
            "tools",
            json!({"description": "Reads files", "operations": ["G"], "mcp": ["files"]}),
        ),
        (ConfigRecord::Loadout, "unopened", json!({"mcp": ["files"]})),
        (
            ConfigRecord::Loadout,
            "elsewhere",
            json!({"operations": ["L"]}),
        ),
        (
            ConfigRecord::Loadout,
            "with-secret",
            json!({"operations": ["G"], "secrets": ["forge"]}),
        ),
    ]
    .map(|(record, key, value)| (record, key.to_owned(), crate::rec(value)));
    source.put_all(&ConfigScope::Global, &records).unwrap();
    let served = crate::controls::tests::served_with_roster(ROLES, Some(source.clone())).await;
    let list = |token: String, operation: &'static str| {
        let url = format!("{}/v1/user/operations/{operation}/loadouts", served.base);
        async move {
            let answer = reqwest::Client::new()
                .get(url)
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            (answer.status(), answer.text().await.unwrap())
        }
    };

    // The names and what each is for, and nothing of what one holds.
    let (status, listed) = list(served.viewer.clone(), "G").await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(
        serde_json::from_str::<Value>(&listed).unwrap(),
        json!({
            "operation_id": "G",
            "loadouts": [{"id": "tools", "description": "Reads files"}],
        })
    );
    let (status, refused) = list(served.viewer.clone(), "L").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let catalog = reqwest::Client::new()
        .get(format!("{}/v1/loadouts", served.base))
        .bearer_auth(&served.viewer)
        .send()
        .await
        .unwrap();
    assert_eq!(catalog.status(), StatusCode::FORBIDDEN);

    let asking =
        |loadout: &str| json!({"title": "Review", "prompt": "Read it.", "loadouts": [loadout]});
    let (status, created) = create(&served, &served.viewer, asking("tools")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{created}");
    for (loadout, reason) in [
        ("unopened", "is not open to Operation"),
        ("elsewhere", "is not open to Operation"),
        ("missing", "is not open to Operation"),
        ("with-secret", "names a secret"),
    ] {
        let (status, refused) = create(&served, &served.viewer, asking(loadout)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{loadout}: {refused}");
        let refused = refused.to_string();
        assert!(
            refused.contains(reason) && refused.contains("config.read"),
            "{loadout}: {refused}"
        );
    }
}
