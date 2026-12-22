//! Follow-up work on a Source item whose Mission was deleted: who may ask for it, what it makes,
//! and that it is audited.

use std::time::Duration;

use ai6::SourceItem;
use ai6::directorates::registry::backend::*;
use ai6::directorates::registry::source_items;
use reqwest::StatusCode;
use serde_json::Value;

use crate::controls::tests::{Served, served_with};

/// The operator may read and create Missions; the viewer may only read.
const ROLES: &str = r#"
    [role.reader]
    actions = ["mission.read"]

    [role.creator]
    actions = ["mission.read", "mission.create"]

    [[rule]]
    subject = "person:viewer-007"
    scope = "operation:G"
    role = "reader"

    [[rule]]
    subject = "person:operator-007"
    scope = "operation:G"
    role = "creator"
"#;

fn item(id: &str) -> SourceItem {
    SourceItem {
        id: id.to_owned(),
        title: format!("Item {id}"),
        body: "It fails.".to_owned(),
        url: None,
        labels: Vec::new(),
        author: None,
        updated: "2026-12-01T00:00:00Z".to_owned(),
        code: None,
        code_tag: None,
        event: None,
    }
}

/// The item `id` of the `gh` instance, polled and made a Mission; its Report's ID and its
/// Mission's key. The Mission is deleted when `retired`.
fn polled(served: &Served, id: &str, retired: bool) -> (String, String) {
    let item = item(id);
    served
        .registry
        .ingest_source_item("G", "gh", &item, "hq")
        .unwrap();
    let key = served
        .registry
        .list_new()
        .unwrap()
        .into_iter()
        .map(|brief| brief.key())
        .next()
        .expect("the item's brief is queued");
    let report = source_items::offer(&served.registry, "G", "gh", &item, 100.0)
        .unwrap()
        .report()
        .id
        .clone();
    if retired {
        served
            .registry
            .claim_with_lease(
                Some(&key),
                "worker",
                Duration::from_secs(60),
                ai6::LeaseMeta::default(),
            )
            .unwrap()
            .unwrap();
        let claimed = served.registry.read_claimed(&key).unwrap().unwrap();
        served
            .registry
            .finish(
                &claimed,
                &ai6::MissionOutcome::bare(true),
                true,
                None,
                Some("worker"),
            )
            .unwrap();
        served.registry.delete_mission(&key, None).unwrap();
        assert!(served.registry.mission_deleted(&key).unwrap());
    }
    (report, key)
}

async fn follow_up(
    served: &Served,
    token: Option<&str>,
    operation: &str,
    report: &str,
) -> (StatusCode, Value) {
    let mut request = reqwest::Client::new().post(format!(
        "{}/v1/user/operations/{operation}/source-items/{report}/follow-up",
        served.base
    ));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

fn followed_up(served: &Served) -> Vec<ai6::AuditRecord> {
    served
        .registry
        .list_audit(500)
        .unwrap()
        .into_iter()
        .filter(|record| record.action == "mission.followed_up")
        .collect()
}

#[tokio::test]
async fn a_follow_up_of_a_retired_item_needs_mission_create_and_is_audited() {
    let served = served_with(ROLES).await;
    let (report, retired) = polled(&served, "o/r#7", true);
    assert!(served.registry.list_new().unwrap().is_empty());

    // Whoever may only read the Operation, and whoever is not signed in, queue nothing.
    let (status, _) = follow_up(&served, Some(&served.viewer), "G", &report).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = follow_up(&served, None, "G", &report).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(served.registry.list_new().unwrap().is_empty());
    assert!(followed_up(&served).is_empty());

    // Whoever may create Missions there queues a Mission of its own, under the person's name.
    let (status, answer) = follow_up(&served, Some(&served.operator), "G", &report).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let made = answer["mission_id"].as_str().unwrap().to_owned();
    assert_ne!(made, retired, "the deleted key is never filed again");
    assert_eq!(answer["operation_id"], "G");
    assert_eq!(answer["report_id"], report.as_str());
    let queued = served.registry.list_new().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].key(), made);
    assert!(served.registry.mission_deleted(&retired).unwrap());
    let audits = followed_up(&served);
    assert_eq!(audits.len(), 1, "{audits:?}");
    assert_eq!(audits[0].actor, "operator-007");
    assert_eq!(audits[0].operation, "G");
    assert!(audits[0].target.starts_with(&made), "{}", audits[0].target);
}

#[tokio::test]
async fn a_follow_up_names_what_stops_it() {
    let served = served_with(ROLES).await;
    let (live, _) = polled(&served, "o/r#8", false);
    let (status, answer) = follow_up(&served, Some(&served.operator), "G", &live).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert!(answer.to_string().contains("is not deleted"), "{answer}");

    // No such item, another Operation's, and a Report that is not an item's are not found.
    for (operation, report) in [("G", "src-nothing"), ("L", live.as_str())] {
        let (status, _) = follow_up(&served, Some(&served.operator), operation, report).await;
        assert!(
            matches!(status, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
            "{operation} {report}: {status}"
        );
    }
    let (status, _) = follow_up(&served, Some(&served.operator), "G", "src-nothing").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(followed_up(&served).is_empty());
}
