//! A person a reverse proxy signed in has her tools: the sign-in's token opens the socket, and the
//! token of the job it starts lists them.

use super::*;
use crate::test_support::PROXY_TEST_SECRET;

#[tokio::test]
async fn a_proxy_sign_in_has_her_tools_listed() {
    let served = served_setup(Setup {
        config: AssistantConfig::default(),
        roster: None,
        own_origin: false,
        page_authenticator: None,
        public_origin: None,
        keys: None,
        unex: None,
        proxied: true,
    })
    .await;
    // What a browser behind the proxy sends; the body presents nothing of its own.
    let signed_in = reqwest::Client::new()
        .post(format!("{}/v1/auth/login", served.base))
        .header("origin", "https://localhost")
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-user", "operator-007")
        .header(crate::PROXY_SECRET_HEADER, PROXY_TEST_SECRET)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(signed_in.status(), StatusCode::CREATED);
    let token = signed_in.json::<Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();

    let (_app, job) = accepted(&served, &token, "Hello.").await;
    let initialized = mcp(
        &served,
        &job.mcp_token,
        "initialize",
        json!({"protocolVersion": "2025-06-18"}),
    )
    .await;
    assert_eq!(initialized.status(), StatusCode::OK);
    let listed = mcp(&served, &job.mcp_token, "tools/list", json!({})).await;
    assert_eq!(listed.status(), StatusCode::OK);
    let listed = listed.json::<Value>().await.unwrap();
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"field_guide"), "{names:?}");
}
