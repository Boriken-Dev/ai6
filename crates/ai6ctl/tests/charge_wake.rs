//! `ai6ctl charge wake`: the reason a wake waits, the turn it started, and the exit codes of `--wait`.

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::Method;
use axum::routing::any;

/// The looks at the charge the stand-in has answered.
type Looks = Arc<Mutex<usize>>;

#[derive(Clone)]
struct Stand {
    /// What the charge's view says of the wake on each look, the last one repeating.
    views: Arc<Vec<&'static str>>,
    answer: &'static str,
    looks: Looks,
}

async fn gateway(
    State(stand): State<Stand>,
    method: Method,
    uri: axum::http::Uri,
) -> (axum::http::StatusCode, String) {
    match (method.as_str(), uri.path()) {
        ("POST", "/v1/user/charges/operation:G/wake") if stand.answer.is_empty() => {
            (axum::http::StatusCode::FORBIDDEN, String::new())
        }
        ("POST", "/v1/user/charges/operation:G/wake") => {
            (axum::http::StatusCode::OK, stand.answer.to_owned())
        }
        ("GET", "/v1/user/charges/operation:G") => {
            let mut looks = stand.looks.lock().unwrap();
            let view = stand.views[(*looks).min(stand.views.len() - 1)];
            *looks += 1;
            (axum::http::StatusCode::OK, view.to_owned())
        }
        _ => (axum::http::StatusCode::NOT_FOUND, String::new()),
    }
}

async fn serve(answer: &'static str, views: Vec<&'static str>) -> String {
    let stand = Stand {
        views: Arc::new(views),
        answer,
        looks: Looks::default(),
    };
    let app = Router::new().fallback(any(gateway)).with_state(stand);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    server
}

async fn wake(server: &str, extra: &[&str]) -> (Option<i32>, String, String) {
    let (server, extra) = (
        server.to_owned(),
        extra
            .iter()
            .map(|arg| (*arg).to_owned())
            .collect::<Vec<_>>(),
    );
    tokio::task::spawn_blocking(move || {
        let output = Command::new(env!("CARGO_BIN_EXE_ai6ctl"))
            .args(["--server", &server, "charge", "wake", "operation:G"])
            .args(extra)
            .env("UNEX_ACCESS_TOKEN", "fixture")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    })
    .await
    .unwrap()
}

const BLOCKED_ANSWER: &str = r#"{"scope":"operation:G","state":"requested","control":"w1","held":true,
  "blocked":{"reason":"turns_used","used":30,"limit":30,"next_at":5000.0}}"#;
const WAITING: &str = r#"{"scope":"operation:G","wakes":[{"id":"w1","by":"x","at":1.0,"stage":"waiting",
  "blocked":{"reason":"turns_used","used":30,"limit":30,"next_at":5000.0}}]}"#;
const STARTED: &str = r#"{"scope":"operation:G","wakes":[{"id":"w1","by":"x","at":1.0,"stage":"started",
  "taken_at":2000.0,"taken_by":"worker","turn_at":2000.0}]}"#;
const GONE: &str = r#"{"scope":"operation:G"}"#;

#[tokio::test]
async fn a_wake_that_waits_prints_the_reason_and_wait_ends_when_the_turn_starts() {
    let server = serve(BLOCKED_ANSWER, vec![WAITING, STARTED]).await;
    let (code, out, err) = wake(&server, &["--wait", "--every", "1"]).await;
    assert_eq!(code, Some(0), "{err}");
    assert!(
        out.contains("BLOCKED\tthe hour's turns are used (30 of 30)"),
        "{out}"
    );
    assert!(out.contains("CHARGE\tTURN"), "{out}");
    assert!(out.contains("operation:G\t2000\tworker\t-"), "{out}");
}

#[tokio::test]
async fn wait_ends_with_its_own_exit_code_when_the_time_is_up() {
    let server = serve(BLOCKED_ANSWER, vec![WAITING]).await;
    let (code, out, err) = wake(&server, &["--wait", "--within", "2", "--every", "1"]).await;
    assert_eq!(code, Some(3), "time up is not a refusal: {out} {err}");
    assert!(out.contains("still waiting after 2s"), "{out}");
    assert!(out.contains("BLOCKED\tthe hour's turns are used"), "{out}");
}

#[tokio::test]
async fn a_wake_that_vanishes_or_is_refused_ends_with_the_failure_code() {
    let server = serve(BLOCKED_ANSWER, vec![GONE]).await;
    let (code, out, _) = wake(&server, &["--wait", "--every", "1"]).await;
    assert_eq!(code, Some(1), "{out}");
    let refused = serve("", vec![GONE]).await;
    let (code, _, err) = wake(&refused, &["--wait"]).await;
    assert_eq!(code, Some(1), "{err}");
}
