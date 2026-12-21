//! A tool acts on the gateway's own routes in process: no router is built for a call, and the
//! route's handler judges the person exactly as it does for a request that came over HTTP.

use std::sync::atomic::Ordering;

use super::*;

#[tokio::test]
async fn a_hundred_tool_calls_build_the_router_no_time() {
    let served = served(AssistantConfig::default()).await;
    let (_app, job) = accepted(&served, &served.admin, "Read the board.").await;
    let before = served.gateway.router_builds.load(Ordering::SeqCst);
    assert_eq!(before, 1, "serving built the router once");
    for _ in 0..100 {
        let answer = call_tool(&served, &job.mcp_token, "board", json!({})).await;
        assert_ne!(answer["isError"], true, "{answer}");
    }
    assert_eq!(served.gateway.router_builds.load(Ordering::SeqCst), before);
}

#[tokio::test]
async fn building_the_router_starts_nothing_and_start_starts_it_once() {
    let served = served(AssistantConfig::default()).await;
    let gateway = test_gateway(
        &served.registry,
        &served.pages_dir,
        &served.denied,
        &served.setup,
        None,
    );
    let assistant = gateway.assistant().unwrap().clone();
    let _ = gateway.clone().router();
    assert!(
        !assistant.log_started(),
        "building the router started the log"
    );
    gateway.start();
    gateway.start();
    assert!(assistant.log_started());
}

#[tokio::test]
async fn a_person_without_the_right_is_refused_through_the_tool_as_through_http() {
    let served = served(AssistantConfig::default()).await;
    let (_app, job) = accepted(&served, &served.viewer, "List the accounts.").await;
    let http = reqwest::Client::new()
        .get(format!("{}/v1/user/accounts", served.base))
        .bearer_auth(&served.viewer)
        .send()
        .await
        .unwrap();
    assert_eq!(http.status(), 403);
    let tool = call_tool(&served, &job.mcp_token, "accounts", json!({})).await;
    assert_eq!(tool["isError"], true, "{tool}");
    let text = tool["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("Refused: AI6's access policy"), "{text}");
    // For a person who holds the right the handler runs: this gateway has no account provider,
    // and says so, where it refused the viewer before it looked.
    let (_app, job) = accepted(&served, &served.admin, "List the accounts.").await;
    let tool = call_tool(&served, &job.mcp_token, "accounts", json!({})).await;
    let text = tool["content"][0]["text"].as_str().unwrap();
    assert!(!text.starts_with("Refused"), "{text}");
    assert!(text.contains("no account provider"), "{text}");
}
