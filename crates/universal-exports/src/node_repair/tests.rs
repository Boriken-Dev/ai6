//! People's repairs of a Station's host: who may ask, that Headquarters is asked and never the
//! target, and who may decide.

use std::sync::Arc;

use ai6::AuditStore as _;
use ai6::directorates::registry::repair_requests::{
    RepairRequest, RepairRequestStore as _, RepairState,
};
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::controls::tests::{STATION_TOKEN, Served, served_configured};

const ROLES: &str = r#"
    [role.host]
    actions = ["station.host"]

    [role.decider]
    actions = ["station.host", "approval.decide"]

    [[rule]]
    subject = "person:viewer-007"
    scope = "station:worker"
    role = "host"

    [[rule]]
    subject = "person:operator-007"
    scope = "station:worker"
    role = "decider"
"#;

async fn served() -> Served {
    served_configured(ROLES, None, None, |gateway| {
        gateway.station_auth(
            crate::SharedStationToken::Allowed,
            crate::DEFAULT_REPLAY_ENTRIES,
        )
    })
    .await
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn audits(served: &Served, action: &str) -> Vec<ai6::AuditRecord> {
    served
        .registry
        .list_audit(500)
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action == action)
        .collect()
}

async fn send(
    served: &Served,
    token: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = reqwest::Client::new()
        .request(method, format!("{}{path}", served.base))
        .bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

/// A Station standing in for Headquarters: takes the next host request for `station`, checks it
/// with `check`, and answers with `answer`.
fn headquarters(
    served: &Served,
    station: &'static str,
    check: impl FnOnce(&Value) + Send + 'static,
    answer: Value,
) -> tokio::task::JoinHandle<()> {
    let base = served.base.clone();
    tokio::spawn(async move {
        let client = reqwest::Client::new();
        // The person's request may arrive later than one poll waits.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let response = loop {
            let response = client
                .get(format!(
                    "{base}/v1/station/host/next?station={station}&wait_ms=5000"
                ))
                .bearer_auth(STATION_TOKEN)
                .send()
                .await
                .unwrap();
            if response.status() != StatusCode::NO_CONTENT || std::time::Instant::now() >= deadline
            {
                break response;
            }
        };
        assert_eq!(response.status(), StatusCode::OK);
        let request: Value = response.json().await.unwrap();
        check(&request);
        let id = request["id"].as_str().unwrap().to_owned();
        let mut answer = answer;
        answer["id"] = json!(id);
        answer["station_id"] = json!(station);
        let posted = client
            .post(format!("{base}/v1/station/host/{id}/result"))
            .bearer_auth(STATION_TOKEN)
            .json(&answer)
            .send()
            .await
            .unwrap();
        assert_eq!(posted.status(), StatusCode::NO_CONTENT);
    })
}

fn ran(stdout: &str) -> Value {
    json!({
        "status": 200,
        "outcome": {
            "outcome": "ran", "verb": "status", "ok": true, "code": 0,
            "stdout": stdout, "stderr": "", "truncated": false, "timed_out": false
        }
    })
}

#[tokio::test]
async fn a_persons_repair_is_relayed_to_headquarters_not_the_target() {
    let served = served().await;
    let worker = headquarters(
        &served,
        "hq",
        |request| {
            assert_eq!(request["station"], "hq", "mailed to Headquarters");
            assert_eq!(request["target"], "worker", "the Station whose host it is");
            assert_eq!(request["actor"], "person:viewer-007");
            assert_eq!(request["ask"]["verb"], "status");
        },
        ran("{}"),
    );
    let (status, body) = send(
        &served,
        &served.viewer,
        reqwest::Method::POST,
        "/v1/user/stations/worker/host/status",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outcome"], "ran");
    assert_eq!(body["stdout"], "{}");
    worker.await.unwrap();

    // Audited before it was asked, with the person as actor and the target Station as resource.
    let asked = audits(&served, "station.host.ask");
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].actor, "viewer-007");
    assert_eq!(asked[0].resource.as_deref(), Some("station:worker"));
    assert!(asked[0].target.contains("verb=status"), "{asked:?}");

    // Nothing waits for the target Station: a Station that is not Headquarters is asked nothing.
    let nobody = reqwest::Client::new()
        .get(format!(
            "{}/v1/station/host/next?station=worker&wait_ms=200",
            served.base
        ))
        .bearer_auth(STATION_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(nobody.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_person_without_station_host_on_that_station_is_refused_on_every_host_route() {
    let served = served().await;
    // `viewer` holds it on `worker`, so ask about `hq`, where nobody holds it.
    for (method, path, body) in [
        (
            reqwest::Method::POST,
            "/v1/user/stations/hq/host/status",
            None,
        ),
        (
            reqwest::Method::POST,
            "/v1/user/stations/hq/host/logs",
            None,
        ),
        (
            reqwest::Method::POST,
            "/v1/user/stations/hq/host/repair",
            Some(json!({"ask": {"verb": "restart"}})),
        ),
        (
            reqwest::Method::GET,
            "/v1/user/stations/hq/host/requests",
            None,
        ),
    ] {
        let (status, _) = send(&served, &served.viewer, method, path, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    assert!(audits(&served, "station.host.ask").is_empty());
}

#[tokio::test]
async fn a_repair_the_profile_holds_answers_202_with_the_request_to_decide() {
    let served = served().await;
    let worker = headquarters(
        &served,
        "hq",
        |request| {
            assert_eq!(request["ask"]["verb"], "install");
            assert_eq!(request["reason"], "the fix");
        },
        json!({
            "status": 202,
            "outcome": {
                "outcome": "waiting",
                "request": {
                    "id": "repair-1", "station": "worker", "verb": "install", "args": [],
                    "args_sha256": "00", "asked_by": "person:viewer-007", "reason": "the fix",
                    "asked_at": 1.0, "expires_at": 9.0e9, "state": "pending"
                },
                "rule": "repair.unattended"
            }
        }),
    );
    let (status, body) = send(
        &served,
        &served.viewer,
        reqwest::Method::POST,
        "/v1/user/stations/worker/host/repair",
        Some(json!({
            "ask": {"verb": "install", "release": "r1", "manifest": "m.json",
                    "manifest_sha256": "ab".repeat(32)},
            "reason": "the fix"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["outcome"], "waiting");
    assert_eq!(body["request"]["id"], "repair-1");
    worker.await.unwrap();

    // A malformed install is refused before Headquarters is asked.
    let (status, _) = send(
        &served,
        &served.viewer,
        reqwest::Method::POST,
        "/v1/user/stations/worker/host/repair",
        Some(json!({"ask": {"verb": "install", "release": "r1", "manifest": "m", "manifest_sha256": "x"}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn deciding_needs_station_host_as_well_as_approval_decide() {
    // An operator who may decide approvals but not reach the Station's host.
    let roles = r#"
        [role.approver]
        actions = ["approval.decide"]

        [[rule]]
        subject = "person:operator-007"
        scope = "station:worker"
        role = "approver"
    "#;
    let served = served_configured(roles, None, None, |gateway| {
        gateway.station_auth(
            crate::SharedStationToken::Allowed,
            crate::DEFAULT_REPLAY_ENTRIES,
        )
    })
    .await;
    let request = RepairRequest::ask("repair-8", "worker", "install", vec![], "charge:m", "x")
        .at(now(), 3600.0);
    served.registry.put_repair_request(&request).unwrap();
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        "/v1/user/stations/worker/host/requests/repair-8/decide",
        Some(json!({"approve": true})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        served
            .registry
            .repair_request("repair-8")
            .unwrap()
            .unwrap()
            .state,
        RepairState::Pending
    );
}

#[tokio::test]
async fn nobody_decides_their_own_request() {
    let served = served().await;
    let request = RepairRequest::ask(
        "repair-9",
        "worker",
        "install",
        vec!["r9".to_owned()],
        "person:operator-007",
        "my own",
    )
    .at(now(), 3600.0);
    served.registry.put_repair_request(&request).unwrap();
    let (status, refused) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        "/v1/user/stations/worker/host/requests/repair-9/decide",
        Some(json!({"approve": true})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(
        served
            .registry
            .repair_request("repair-9")
            .unwrap()
            .unwrap()
            .state,
        RepairState::Pending
    );
}

#[tokio::test]
async fn only_approval_decide_decides_a_request_and_the_decision_is_audited_first() {
    let served = served().await;
    let request = RepairRequest::ask(
        "repair-7",
        "worker",
        "install",
        vec!["r7".to_owned()],
        "charge:m",
        "the fix",
    )
    .at(now(), 3600.0);
    served.registry.put_repair_request(&request).unwrap();
    let decide = "/v1/user/stations/worker/host/requests/repair-7/decide";

    // `viewer` may read the requests, not decide them.
    let (status, listed) = send(
        &served,
        &served.viewer,
        reqwest::Method::GET,
        "/v1/user/stations/worker/host/requests",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["requests"][0]["state"], "pending");
    let (status, _) = send(
        &served,
        &served.viewer,
        reqwest::Method::POST,
        decide,
        Some(json!({"approve": true})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        served
            .registry
            .repair_request("repair-7")
            .unwrap()
            .unwrap()
            .state,
        RepairState::Pending
    );
    assert!(audits(&served, "station.host.repair.decide").is_empty());

    let (status, decided) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        decide,
        Some(json!({"approve": true, "note": "go"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["state"], "approved");
    assert_eq!(decided["decided_by"], "person:operator-007");
    let written = audits(&served, "station.host.repair.decide");
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].resource.as_deref(), Some("station:worker"));
    assert!(
        written[0].target.contains("request=repair-7"),
        "{written:?}"
    );

    // A decision is made once, and a request of another Station is not found here.
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        decide,
        Some(json!({"approve": false})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        "/v1/user/stations/worker/host/requests/nope/decide",
        Some(json!({"approve": true})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let _ = Arc::new(());
}
