//! The shared memory tools at AI6's two MCP edges: which tools are listed, what a stale write
//! answers, what `memory_versions` lists, and that a write from `/v1/mcp` waits for the person.

use super::external::{external, external_tool, fenced_value, operator_key, served_with_keys};
use super::*;

const MEMORY_TOOLS: [&str; 5] = [
    "memory_search",
    "memory_read",
    "memory_write",
    "memory_forget",
    "memory_versions",
];
const OLD_NAMES: [&str; 3] = ["read_report", "file_report", "forget_report"];

fn data(answer: &Value, tool: &str) -> Value {
    assert_eq!(answer["isError"], false, "{answer}");
    fenced_value(answer, tool)
}

fn refusal(answer: &Value) -> Value {
    assert_eq!(answer["isError"], true, "{answer}");
    serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn both_endpoints_list_the_five_memory_tools_and_not_the_old_four() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_app, job) = accepted(&served, &served.operator, "Hello.").await;
    let hers: Value = mcp(&served, &job.mcp_token, "tools/list", json!({}))
        .await
        .json()
        .await
        .unwrap();
    let (_, key) = operator_key(&served).await;
    let outside: Value = external(&served, &key, "tools/list", json!({}))
        .await
        .json()
        .await
        .unwrap();
    for listed in [hers, outside] {
        let names: Vec<&str> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        for tool in MEMORY_TOOLS {
            assert!(names.contains(&tool), "{tool} is listed");
        }
        for old in OLD_NAMES {
            assert!(!names.contains(&old), "{old} is gone");
        }
        assert!(names.contains(&"reports"), "the assessment listing stays");
        assert!(
            !names.contains(&"report_versions"),
            "memory_versions replaces it"
        );
    }
}

#[tokio::test]
async fn a_stale_write_answers_the_revision_the_memory_is_at_and_versions_lists_what_was_kept() {
    let served = served(AssistantConfig::default()).await;
    let (_app, job) = accepted(&served, &served.operator, "Remember tea.").await;
    let token = &job.mcp_token;
    let kept = data(
        &call_tool(
            &served,
            token,
            "memory_write",
            json!({"title": "Tea", "text": "Likes tea."}),
        )
        .await,
        "memory_write",
    );
    assert_eq!(kept["outcome"], "kept");
    assert_eq!(kept["revision"], 1);
    let id = kept["id"].as_str().unwrap();
    let second = data(
        &call_tool(
            &served,
            token,
            "memory_write",
            json!({"id": id, "revision": 1, "title": "Tea", "text": "Likes green tea."}),
        )
        .await,
        "memory_write",
    );
    assert_eq!(second["revision"], 2);

    let stale = refusal(
        &call_tool(
            &served,
            token,
            "memory_write",
            json!({"id": id, "revision": 1, "title": "Tea", "text": "Likes coffee."}),
        )
        .await,
    );
    assert_eq!(stale["error"], "stale");
    assert_eq!(
        stale["revision"], 2,
        "the answer says where the memory is now"
    );
    let again = refusal(
        &call_tool(
            &served,
            token,
            "memory_forget",
            json!({"id": id, "revision": 1}),
        )
        .await,
    );
    assert_eq!(again["error"], "stale");
    assert_eq!(again["revision"], 2);

    let versions = data(
        &call_tool(&served, token, "memory_versions", json!({"id": id})).await,
        "memory_versions",
    );
    assert_eq!(versions["revision"], 2);
    let prior = versions["versions"].as_array().unwrap();
    assert_eq!(prior.len(), 1, "{versions}");
    assert_eq!(prior[0]["revision"], 1);
    assert_eq!(prior[0]["text"], "Likes tea.");
}

#[tokio::test]
async fn a_memory_write_at_the_outside_endpoint_is_a_proposal_and_changes_nothing() {
    let served = served_with_keys(AssistantConfig::default()).await;
    let (_, key) = super::outside_proposals::proposing_key(&served).await;
    let filed = external_tool(
        &served,
        &key,
        "memory_write",
        json!({"title": "Tea", "text": "Likes tea."}),
    )
    .await;
    let answer = data(&filed, "memory_write");
    assert_eq!(answer["outcome"], "proposed", "{answer}");
    assert!(answer["proposal"].is_string());
    let found = external_tool(&served, &key, "memory_search", json!({"words": "tea"})).await;
    assert_eq!(
        data(&found, "memory_search")["total"],
        0,
        "nothing was kept"
    );
}
