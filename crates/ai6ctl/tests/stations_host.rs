//! `ai6ctl stations host` against a stand-in gateway that records what it was asked.

use std::process::Command;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::routing::any;

type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

async fn stand_in(
    State(seen): State<Seen>,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> impl IntoResponse {
    seen.lock().unwrap().push((
        method.to_string(),
        uri.path().to_owned(),
        String::from_utf8_lossy(&body).into_owned(),
    ));
    let waiting = r#"{"outcome":"waiting","rule":"repair.unattended","request":{"id":"repair-1","station":"worker","verb":"install","args":[],"args_sha256":"00","asked_by":"person:ana","reason":"fix","asked_at":1.0,"expires_at":9.0,"state":"pending"}}"#;
    match (method.as_str(), uri.path()) {
        ("POST", "/v1/user/stations/worker/host/status") => (
            StatusCode::OK,
            r#"{"outcome":"ran","verb":"status","ok":true,"code":0,"stdout":"{\"ok\":true}\u001b[31m","stderr":"","truncated":false,"timed_out":false}"#,
        ),
        ("POST", "/v1/user/stations/worker/host/repair") => (StatusCode::ACCEPTED, waiting),
        ("GET", "/v1/user/stations/worker/host/requests") => (
            StatusCode::OK,
            r#"{"station":"worker","requests":[{"id":"repair-1","station":"worker","verb":"install","args":[],"args_sha256":"00","asked_by":"person:ana","reason":"fix","asked_at":1.0,"expires_at":9.0,"state":"pending"}]}"#,
        ),
        ("POST", "/v1/user/stations/worker/host/requests/repair-1/decide") => (
            StatusCode::OK,
            r#"{"id":"repair-1","station":"worker","verb":"install","args":[],"args_sha256":"00","asked_by":"person:ana","reason":"fix","asked_at":1.0,"expires_at":9.0,"state":"approved"}"#,
        ),
        _ => (StatusCode::NOT_FOUND, "{}"),
    }
}

async fn serve() -> (String, Seen) {
    let seen = Seen::default();
    let app = Router::new()
        .fallback(any(stand_in))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, seen)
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
async fn status_reads_the_hosts_answer_and_prints_no_control_character() {
    let (server, seen) = serve().await;
    let (ok, out, err) = ai6ctl(&server, &["stations", "host", "worker", "status"]).await;
    assert!(ok, "{err}");
    assert!(out.contains("{\"ok\":true}"), "{out}");
    assert!(
        !out.contains('\u{1b}'),
        "a terminal escape in the host's words: {out:?}"
    );
    assert_eq!(
        seen.lock().unwrap()[0].1,
        "/v1/user/stations/worker/host/status"
    );
}

#[tokio::test]
async fn a_held_repair_names_the_request_and_asks_for_the_decision() {
    let (server, seen) = serve().await;
    let (ok, out, err) = ai6ctl(
        &server,
        &[
            "stations",
            "host",
            "worker",
            "repair",
            "install",
            "--release",
            "r1",
            "--manifest",
            "m.json",
            "--manifest-sha256",
            &"ab".repeat(32),
            "--reason",
            "fix",
        ],
    )
    .await;
    assert!(ok, "{err}");
    assert!(
        out.contains("repair-1") && out.contains("decide repair-1"),
        "{out}"
    );
    let body = seen.lock().unwrap()[0].2.clone();
    assert!(
        body.contains("\"verb\":\"install\"") && body.contains("\"reason\":\"fix\""),
        "{body}"
    );

    // An install without its manifest's hash is refused before any request is made.
    let before = seen.lock().unwrap().len();
    let (ok, _, err) = ai6ctl(
        &server,
        &[
            "stations",
            "host",
            "worker",
            "repair",
            "install",
            "--release",
            "r1",
        ],
    )
    .await;
    assert!(!ok && err.contains("--manifest"), "{err}");
    assert_eq!(seen.lock().unwrap().len(), before);
}

#[tokio::test]
async fn requests_are_listed_and_a_decision_is_posted_to_its_route() {
    let (server, seen) = serve().await;
    let (ok, out, err) = ai6ctl(&server, &["stations", "host", "worker", "requests"]).await;
    assert!(ok, "{err}");
    assert!(out.contains("repair-1") && out.contains("pending"), "{out}");
    // A decision names itself: neither word is not a yes.
    let (ok, _, err) = ai6ctl(
        &server,
        &[
            "stations", "host", "worker", "decide", "repair-1", "--note", "go",
        ],
    )
    .await;
    assert!(!ok, "a decision with neither --approve nor --deny was made");
    assert!(
        err.contains("--approve") || err.contains("approve"),
        "{err}"
    );
    let (ok, out, err) = ai6ctl(
        &server,
        &[
            "stations",
            "host",
            "worker",
            "decide",
            "repair-1",
            "--approve",
            "--note",
            "go",
        ],
    )
    .await;
    assert!(ok, "{err}");
    assert!(out.contains("approved"), "{out}");
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen[1].1,
        "/v1/user/stations/worker/host/requests/repair-1/decide"
    );
    assert_eq!(seen.len(), 2, "the refused decision reached no route");
    assert!(seen[1].2.contains("\"approve\":true"), "{}", seen[1].2);
}
