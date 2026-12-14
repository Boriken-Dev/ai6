//! `ai6ctl mission-proposals` against a stand-in gateway that records what it was asked.

use std::process::Command;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{Method, Uri};
use axum::response::IntoResponse;
use axum::routing::any;
use serde_json::{Value, json};

type Seen = Arc<Mutex<Vec<(String, String)>>>;

#[derive(Clone)]
struct StandIn {
    seen: Seen,
    proposals: Value,
}

async fn stand_in(State(state): State<StandIn>, method: Method, uri: Uri) -> impl IntoResponse {
    let path = uri.path().to_owned();
    state
        .seen
        .lock()
        .unwrap()
        .push((method.to_string(), path.clone()));
    let id = state.proposals[0]["id"].as_str().unwrap().to_owned();
    let base = "/v1/user/operations/G/mission-proposals";
    if method == Method::GET && path == base {
        return axum::Json(state.proposals).into_response();
    }
    let decided = |state: &str, handle: Value| {
        axum::Json(json!({
            "operation_id": "G", "proposal_id": id, "mission_id": handle,
            "handle": handle, "state": state,
        }))
        .into_response()
    };
    if path == format!("{base}/{id}/approve") {
        return decided("queued", json!("proposed-1"));
    }
    if path == format!("{base}/{id}/reject") {
        return decided("rejected", Value::Null);
    }
    axum::http::StatusCode::NOT_FOUND.into_response()
}

async fn serve() -> (String, Seen, String) {
    let brief: ai6::Brief = serde_json::from_value(json!({
        "title": "Split the loader\u{1b}[31m", "role": "case-officer",
        "tags": ["review"], "stations": ["worker"],
    }))
    .unwrap();
    let proposal = ai6::MissionProposal::try_new(
        "G",
        ai6::directorates::m::identity::MissionId::try_new("parent").unwrap(),
        "007",
        ai6::directorates::m::identity::RunId::try_new("run-1").unwrap(),
        "key",
        brief,
        &Default::default(),
    )
    .unwrap();
    let id = proposal.id.clone();
    let seen = Seen::default();
    let state = StandIn {
        seen: seen.clone(),
        proposals: json!([serde_json::to_value(&proposal).unwrap()]),
    };
    let app = Router::new().fallback(any(stand_in)).with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, seen, id)
}

async fn ai6ctl(server: &str, args: &[&str]) -> (bool, String, String) {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let server = server.to_owned();
    tokio::task::spawn_blocking(move || {
        let output = Command::new(env!("CARGO_BIN_EXE_ai6ctl"))
            .arg("--server")
            .arg(server)
            .args(args)
            .env("UNEX_ACCESS_TOKEN", "token")
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn mission_proposals_are_listed_shown_approved_and_rejected() {
    let (server, seen, id) = serve().await;
    let (ok, listed, stderr) =
        ai6ctl(&server, &["mission-proposals", "list", "--operation", "G"]).await;
    assert!(ok, "{stderr}");
    assert!(listed.starts_with("ID\tPROPOSER"), "{listed}");
    assert!(
        listed.contains(&format!("{id}\t007\tparent\t")) && listed.contains("\tcase-officer\t"),
        "{listed}"
    );
    assert!(
        !listed.contains('\u{1b}'),
        "the Agent's text hides no control character: {listed}"
    );

    let (ok, shown, stderr) = ai6ctl(
        &server,
        &["mission-proposals", "show", &id, "--operation", "G"],
    )
    .await;
    assert!(ok, "{stderr}");
    assert!(shown.contains("role\tcase-officer"), "{shown}");
    assert!(shown.contains("stations\tworker"), "{shown}");
    assert!(shown.contains("tags\treview"), "{shown}");
    assert!(shown.contains("vetting\tpending"), "{shown}");

    let (ok, _, stderr) = ai6ctl(
        &server,
        &["mission-proposals", "show", "nope", "--operation", "G"],
    )
    .await;
    assert!(!ok);
    assert!(stderr.contains("no pending Mission proposal"), "{stderr}");

    let (ok, approved, stderr) = ai6ctl(
        &server,
        &["mission-proposals", "approve", &id, "--operation", "G"],
    )
    .await;
    assert!(ok, "{stderr}");
    assert!(
        approved.contains(&format!("{id}\tqueued\tproposed-1")),
        "{approved}"
    );
    let (ok, rejected, stderr) = ai6ctl(
        &server,
        &["mission-proposals", "reject", &id, "--operation", "G"],
    )
    .await;
    assert!(ok, "{stderr}");
    assert!(
        rejected.contains(&format!("{id}\trejected\t-")),
        "{rejected}"
    );

    let seen = seen.lock().unwrap();
    let base = "/v1/user/operations/G/mission-proposals";
    assert_eq!(seen[0], ("GET".to_owned(), base.to_owned()));
    assert_eq!(seen[3], ("POST".to_owned(), format!("{base}/{id}/approve")));
    assert_eq!(seen[4], ("POST".to_owned(), format!("{base}/{id}/reject")));
}
