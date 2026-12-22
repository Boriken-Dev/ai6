//! `ai6ctl held-briefs` against a stand-in gateway that refuses a reader.

use std::process::Command;

use axum::Router;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::any;
use serde_json::json;

async fn refuse() -> impl IntoResponse {
    (
        StatusCode::FORBIDDEN,
        axum::Json(json!({"error": "request is not authorized"})),
    )
}

async fn serve() -> String {
    let app = Router::new().fallback(any(refuse));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    base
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
async fn a_refused_held_brief_list_names_mission_create_and_that_read_is_not_enough() {
    let server = serve().await;
    let (ok, _, err) = ai6ctl(&server, &["held-briefs", "list", "--operation", "g"]).await;
    assert!(
        !ok && err.contains("mission.create") && err.contains("not enough"),
        "{err}"
    );
}

#[tokio::test]
async fn the_verb_help_states_the_requirement() {
    let server = serve().await;
    let (ok, out, err) = ai6ctl(&server, &["held-briefs", "list", "--help"]).await;
    assert!(ok, "{err}");
    assert!(out.contains("mission.read is not enough"), "{out}");
}

#[tokio::test]
async fn the_summary_prints_what_the_gateway_sends_and_asks_for_mission_read() {
    let app = Router::new()
        .route(
            "/v1/user/operations/g/held-briefs/summary",
            axum::routing::get(|| async {
                axum::Json(json!([
                    {"key": "k-1", "source": "source:github", "title": "Crash",
                     "kinds": ["duplicate", "review"], "held_at": 10.0, "handle": "ops-1"},
                    {"key": "k-2", "source": "source:github", "kinds": ["screening"], "held_at": 11.0}
                ]))
            }),
        )
        .fallback(any(refuse));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let (ok, out, err) = ai6ctl(&server, &["held-briefs", "summary", "--operation", "g"]).await;
    assert!(ok, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0],
        "KEY\tSOURCE\tTITLE\tHELD_UNIX\tKINDS\tHANDLE\tELIGIBLE_UNIX\tREASON"
    );
    assert_eq!(
        lines[1],
        "k-1\tsource:github\tCrash\t10\tduplicate,review\tops-1\t-\t-"
    );
    assert_eq!(lines[2], "k-2\tsource:github\t-\t11\tscreening\t-\t-\t-");

    let denied = serve().await;
    let (ok, _, err) = ai6ctl(&denied, &["held-briefs", "summary", "--operation", "g"]).await;
    assert!(!ok && err.contains("mission.read"), "{err}");
}

#[tokio::test]
async fn held_summary_shows_the_next_eligible_time() {
    let app = Router::new()
        .route(
            "/v1/user/operations/g/held-briefs/summary",
            axum::routing::get(|| async {
                axum::Json(json!([
                    {"key": "k-1", "source": "source:github", "title": "Crash",
                     "kinds": ["rate"], "held_at": 10.0,
                     "reason": "2 briefs from source:github passed in the last hour; the Operation allows 1",
                     "eligible_at": 3610.0},
                    {"key": "k-2", "source": "source:github", "kinds": ["rate"], "held_at": 11.0,
                     "reason": "too many"}
                ]))
            }),
        )
        .fallback(any(refuse));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let (ok, out, err) = ai6ctl(&server, &["held-briefs", "summary", "--operation", "g"]).await;
    assert!(ok, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert!(
        lines[0].ends_with("\tELIGIBLE_UNIX\tREASON"),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].ends_with(
            "\t3610\t2 briefs from source:github passed in the last hour; the Operation allows 1"
        ),
        "{}",
        lines[1]
    );
    assert!(lines[2].ends_with("\t-\ttoo many"), "{}", lines[2]);
}
