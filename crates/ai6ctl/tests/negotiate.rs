//! `ai6ctl --negotiate` as a process, against a stand-in gateway that asks for a ticket: what it
//! says and does where this computer has none, and when it asks for none. What a ticket gets and
//! that the token is revoked is tested beside the code, with tickets of the tests' own.

use std::process::Command;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::any;

/// Each request's path and `Authorization`.
type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

async fn stand_in(State(seen): State<Seen>, uri: Uri, headers: HeaderMap) -> Response {
    let authorization = headers
        .get(AUTHORIZATION)
        .map(|value| value.to_str().unwrap().to_owned());
    seen.lock()
        .unwrap()
        .push((uri.path().to_owned(), authorization));
    match uri.path() {
        "/v1/auth/negotiate" => {
            (StatusCode::UNAUTHORIZED, [(WWW_AUTHENTICATE, "Negotiate")]).into_response()
        }
        "/health" | "/ready" => StatusCode::OK.into_response(),
        _ => StatusCode::FORBIDDEN.into_response(),
    }
}

/// Runs `ai6ctl` against the stand-in with no ticket to be found: whether it succeeded, what it
/// said on standard error, and what the stand-in got.
async fn ai6ctl(
    args: &'static [&'static str],
    env: &'static [(&'static str, &'static str)],
) -> (bool, String, Vec<(String, Option<String>)>) {
    let seen = Seen::default();
    let app = Router::new()
        .fallback(any(stand_in))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let output = tokio::task::spawn_blocking(move || {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("krb5.conf");
        std::fs::write(&config, "[libdefaults]\ndefault_realm = NOWHERE.TEST\n").unwrap();
        Command::new(env!("CARGO_BIN_EXE_ai6ctl"))
            .args(["--server", &base])
            .args(args)
            .env_remove("UNEX_ACCESS_TOKEN")
            .env_remove("UNEX_AUTH")
            .env("KRB5_CONFIG", config)
            .env("KRB5CCNAME", dir.path().join("no-tickets"))
            .env("KRB5_CLIENT_KTNAME", dir.path().join("no-keys"))
            .envs(env.iter().copied())
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    server.abort();
    let seen = seen.lock().unwrap().clone();
    let said = String::from_utf8(output.stderr).unwrap();
    (output.status.success(), said, seen)
}

/// Not on Windows, where the system would ask the real domain for a ticket.
#[cfg(all(unix, feature = "negotiate"))]
#[tokio::test]
async fn a_computer_without_a_ticket_says_so_and_sends_nothing() {
    for (args, env) in [
        (&["--negotiate", "stations"][..], &[][..]),
        (&["stations"][..], &[("UNEX_AUTH", "negotiate")][..]),
    ] {
        let (ok, said, seen) = ai6ctl(args, env).await;
        assert!(!ok);
        assert!(said.contains("this computer has no ticket"), "{said}");
        assert_eq!(seen, [("/v1/auth/negotiate".to_owned(), None)]);
    }
}

#[tokio::test]
async fn a_token_at_hand_is_used_and_no_ticket_asked_for() {
    let token = &[("UNEX_ACCESS_TOKEN", "at-hand")];
    let (_, _, seen) = ai6ctl(&["--negotiate", "stations"], token).await;
    let bearer = Some("Bearer at-hand".to_owned());
    assert_eq!(seen, [("/v1/stations".to_owned(), bearer)]);
}

#[tokio::test]
async fn a_command_that_needs_no_token_asks_for_no_ticket() {
    let (ok, said, seen) = ai6ctl(&["--negotiate", "health"], &[]).await;
    assert!(ok, "{said}");
    assert!(seen.iter().all(|(path, _)| path != "/v1/auth/negotiate"));
}

#[tokio::test]
async fn another_way_in_the_variable_is_refused() {
    let (ok, said, seen) = ai6ctl(&["stations"], &[("UNEX_AUTH", "password")]).await;
    assert!(!ok);
    assert!(said.contains("UNEX_AUTH takes only `negotiate`"), "{said}");
    assert!(seen.is_empty());
}
