//! Limits, quota windows, usage, cost and the errors that are limits.

use super::*;

#[test]
fn a_rejected_rate_limit_event_becomes_a_limit_with_its_reset_time() {
    let value = json!({
        "type": "rate_limit_event",
        "session_id": "claude-session-7",
        "rate_limit_info": {
            "status": "rejected",
            "resetsAt": 1_790_000_000,
            "rateLimitType": "five_hour"
        }
    });
    let event = decoded(&value, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    let limit = event.limit.expect("a limit");
    assert_eq!(limit.resets_at, Some(1_790_000_000));
    assert_eq!(limit.bucket.as_deref(), Some("five_hour"));
    assert_eq!(limit.kind, Some(LimitKind::UsageQuota));
    assert_eq!(limit.continuable, Some(true));
    assert!(limit.can_continue());
}

#[test]
fn a_limit_carries_the_kind_claude_code_names_or_its_words_say() {
    let overage = json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "rejected", "rateLimitType": "overage" }
    });
    let limit = decoded(&overage, b"{}".to_vec()).unwrap().limit.unwrap();
    assert_eq!(limit.kind, Some(LimitKind::Credit));
    assert_eq!(limit.continuable, Some(true));

    let result = |text: &str, status: Option<i64>| {
        let mut value = json!({ "type": "result", "is_error": true, "result": text });
        if let Some(status) = status {
            value["api_error_status"] = json!(status);
        }
        decoded(&value, b"{}".to_vec()).unwrap().limit.unwrap()
    };
    let quota = result("Claude AI usage limit reached|1790000000", None);
    assert_eq!(quota.kind, Some(LimitKind::UsageQuota));
    assert_eq!(quota.continuable, Some(true));
    assert_eq!(quota.resets_at, Some(1_790_000_000));
    let rate = result("API Error: Request rejected (429)", Some(429));
    assert_eq!(rate.kind, Some(LimitKind::RateLimit));
    assert!(rate.can_continue());
    // The words may be the model's: a full window is told by Claude Code's own reason alone.
    let words = "API Error: 429 prompt is too long for the context window";
    assert_eq!(result(words, Some(429)).kind, Some(LimitKind::RateLimit));
    let window = json!({ "type": "result", "is_error": true, "result": words, "terminal_reason": "prompt_too_long" });
    let window = decoded(&window, b"{}".to_vec()).unwrap().limit.unwrap();
    assert_eq!(window.kind, Some(LimitKind::ContextWindow));
    assert_eq!(window.continuable, Some(false));
    assert!(!window.can_continue());
}

#[test]
fn every_rate_limit_event_reports_its_window_as_quota() {
    let rejected = json!({
        "type": "rate_limit_event",
        "session_id": "claude-session-7",
        "rate_limit_info": {
            "status": "rejected",
            "resetsAt": 1_790_000_000,
            "rateLimitType": "five_hour"
        }
    });
    let rejected = quota_of(&rejected);
    assert_eq!(rejected[0].id, "five_hour");
    assert_eq!(UsageReport::fraction_permille(&rejected[0]), None);
    assert_eq!(rejected[0].status, BucketStatus::Exhausted);
    assert_eq!(
        rejected[0].refill,
        Refill::FixedWindow {
            length: None,
            resets_at: Some(1_790_000_000)
        }
    );
    let warning = json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "allowed_warning", "resetsAt": 1_790_000_000 }
    });
    let quota = quota_of(&warning);
    assert_eq!(quota[0].id, "unknown");
    assert_eq!(quota[0].status, BucketStatus::Warning);
    // `utilization` is in the SDK's published SDKRateLimitInfo type; only a fraction is
    // taken, since its scale is not documented there.
    let measured = json!({
        "type": "rate_limit_event",
        "rate_limit_info": {
            "status": "allowed",
            "rateLimitType": "seven_day",
            "utilization": 0.25
        }
    });
    assert_eq!(
        UsageReport::fraction_permille(&quota_of(&measured)[0]),
        Some(250)
    );
    let percent = json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "allowed", "utilization": 25 }
    });
    assert_eq!(UsageReport::fraction_permille(&quota_of(&percent)[0]), None);
    let result = json!({ "type": "result", "result": "done" });
    assert!(quota_of(&result).is_empty());
}

fn quota_of(value: &Value) -> Vec<Bucket> {
    decoded(value, b"{}".to_vec())
        .unwrap()
        .report
        .map(|report| report.buckets)
        .unwrap_or_default()
}

fn spend_of(value: &Value) -> Option<Spend> {
    decoded(value, b"{}".to_vec())?.report?.spend
}

#[test]
fn an_allowed_rate_limit_event_is_not_a_limit() {
    let value = json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "allowed_warning", "resetsAt": 1_790_000_000 }
    });
    let event = decoded(&value, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "rate_limit_event");
    assert_eq!(event.limit, None);
}

#[test]
fn a_usage_limit_result_carries_the_reset_time_after_the_pipe() {
    for (reset, expected) in [
        ("1790000000", 1_790_000_000),
        ("1790000000000", 1_790_000_000),
    ] {
        let value = json!({
            "type": "result",
            "is_error": true,
            "result": format!("Claude AI usage limit reached|{reset}")
        });
        let event = decoded(&value, b"{}".to_vec()).unwrap();
        assert_eq!(
            event.kind, LIMIT_EVENT,
            "not completed: the Run did not finish"
        );
        assert_eq!(event.limit.unwrap().resets_at, Some(expected));
        assert!(event.text.unwrap().contains("usage limit reached"));
    }
}

#[test]
fn a_limit_without_a_parsable_reset_time_still_parks_the_run() {
    let value = json!({
        "type": "result",
        "is_error": true,
        "result": "5-hour limit reached \u{2219} resets 3pm"
    });
    let limit = decoded(&value, b"{}".to_vec()).unwrap().limit.unwrap();
    assert_eq!(limit.resets_at, None);
    assert_eq!(limit.bucket.as_deref(), Some("five_hour"));
}

/// As Claude Code 2.1.316 reports a 429 from a LiteLLM gateway, past its retries.
#[test]
fn a_gateway_refusing_for_quota_is_a_limit_with_no_reset_time() {
    let (limit, text) = decode_limit(&serde_json::json!({
        "type": "result",
        "subtype": "success",
        "is_error": true,
        "api_error_status": 429,
        "terminal_reason": "api_error",
        "result": "API Error: Request rejected (429) · litellm.RateLimitError: GeminiException \
                       - quota exceeded. Received Model Group=gemini-free",
    }))
    .expect("a limit");
    assert_eq!(limit.resets_at, None);
    assert_eq!(limit.retry_after, None);
    assert!(text.unwrap().contains("Request rejected (429)"));
    assert!(
        decode_limit(&serde_json::json!({
            "type": "result",
            "is_error": true,
            "api_error_status": 500,
            "result": "API Error: 500 upstream",
        }))
        .is_none(),
        "another status is no limit"
    );
}

/// A payment refusal is a credit limit that another account may meet, and a conversation too long for the model is
/// the limit that follows the work, which no account gets past.
#[test]
fn a_payment_refusal_and_a_prompt_too_long_are_limits_of_their_own_kind() {
    let (credit, _) = decode_limit(&json!({
        "type": "result",
        "is_error": true,
        "api_error_status": 402,
        "result": "API Error: 402 payment required",
    }))
    .expect("a 402 is a limit");
    assert_eq!(credit.kind, Some(LimitKind::Credit));
    assert!(credit.can_continue(), "another account may have credit");
    let too_long = decoded(
        &json!({
            "type": "result",
            "subtype": "error_during_execution",
            "is_error": true,
            "terminal_reason": "prompt_too_long",
            "result": "Prompt is too long",
        }),
        b"{}".to_vec(),
    )
    .unwrap();
    assert_eq!(too_long.kind, LIMIT_EVENT);
    let window = too_long.limit.expect("a limit");
    assert_eq!(window.kind, Some(LimitKind::ContextWindow));
    assert!(
        !window.can_continue(),
        "a longer wait or another account does not help"
    );
}

fn failed_result() -> Value {
    failed_with(401)
}

fn failed_with(status: u64) -> Value {
    json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "api_error_status": status, "result": format!("API Error: {status}")})
}

fn shared_with_plugin(plugin: bool) -> Arc<Shared> {
    let shared = Arc::new(Shared::new(None, None, Arc::new(Link::default())));
    shared.holds_failures.store(plugin, Ordering::Release);
    shared
}

fn feed(shared: &Shared, value: &Value) {
    let line = read_line(value);
    shared.line(&line, || coqui_acp_claude::limit_of_line(value), || None);
}

/// With the plugin on, the reason a turn failed arrives after its `result` line; a limit the plugin states makes
/// the turn a limit, and any other reason leaves the failure the line said.
#[test]
fn a_turn_that_failed_is_a_limit_when_the_plugin_says_so_and_a_failure_when_it_does_not() {
    let shared = shared_with_plugin(true);
    feed(&shared, &failed_result());
    assert!(kinds(&shared).is_empty(), "held for the plugin's word");
    let mut hit = LimitHit::new(0);
    hit.kind = Some(LimitKind::Unclassified);
    shared.tell(ClaudeEvent::TurnEnd(TurnEnd::Limited(hit)));
    let events: Vec<_> = shared.events.lock().unwrap().drain(..).collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].kind, LIMIT_EVENT);
    assert_eq!(
        events[0].limit.as_ref().and_then(|hit| hit.kind.clone()),
        Some(LimitKind::Unclassified)
    );
    assert!(
        events[0]
            .text
            .as_deref()
            .is_some_and(|text| text.contains("API Error: 401")),
        "the line's words stay: {:?}",
        events[0].text
    );
    // No reason that is a limit: the failure the line said.
    feed(&shared, &failed_result());
    shared.tell(ClaudeEvent::TurnEnd(TurnEnd::Failed("x".into())));
    assert_eq!(kinds(&shared), ["failed"]);
    // A Claude Code that exits before the plugin answers still reports the turn.
    shared.events.lock().unwrap().clear();
    feed(&shared, &failed_result());
    shared.tell(ClaudeEvent::Exited("exit 1".to_owned()));
    assert_eq!(kinds(&shared), ["failed", "failed"]);
    // Without the plugin no word but the line's own makes it a limit.
    let plain = shared_with_plugin(false);
    feed(&plain, &failed_result());
    let mut hit = LimitHit::new(0);
    hit.kind = Some(LimitKind::Unclassified);
    plain.tell(ClaudeEvent::TurnEnd(TurnEnd::Limited(hit)));
    assert_eq!(kinds(&plain), ["failed"]);
}

/// A report is advice: anything that can read the listener's token can post one. A `billing_error` posted before a
/// real 5xx is no credit limit, since the turn's own result line bears out no such status.
#[test]
fn a_forged_limit_report_does_not_turn_a_server_error_into_a_limit() {
    let shared = shared_with_plugin(true);
    feed(&shared, &failed_with(500));
    let mut forged = LimitHit::new(0);
    forged.kind = Some(LimitKind::Credit);
    shared.tell(ClaudeEvent::TurnEnd(TurnEnd::Limited(forged)));
    let events: Vec<_> = shared.events.lock().unwrap().drain(..).collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].kind, "failed", "no credit limit: {events:?}");
    assert!(events[0].limit.is_none());
}

/// Reports are replaced by the newer, so the queue holds one per turn however many are posted.
#[test]
fn the_facts_queue_holds_the_newest_report_and_only_one() {
    let shared = shared_with_plugin(true);
    for agent in ["first", "second", "third"] {
        shared.tell(ClaudeEvent::TurnMeta(BTreeMap::from([(
            "claude:subagents".to_owned(),
            json!([{"agent_id": agent}]),
        )])));
    }
    let events: Vec<_> = shared.events.lock().unwrap().drain(..).collect();
    assert_eq!(events.len(), 1, "{events:?}");
    let facts = ai6::TurnFacts::of(&events[0]).unwrap();
    assert_eq!(facts.subagents[0].agent_id.as_deref(), Some("third"));
}

/// A Run placed on a Theater runs away from the listener: the plugin stays off and the Run says so.
#[test]
fn the_hook_plugin_stays_off_for_a_run_placed_on_a_theater() {
    let placed = BTreeMap::from([("AI6_THEATER_MCP_URL".to_owned(), "x".to_owned())]);
    assert!(on_a_theater(&placed));
    assert!(!on_a_theater(&BTreeMap::from([(
        "PATH".to_owned(),
        "/bin".to_owned()
    )])));
}

/// The facts the plugin reports of a turn reach the Run as an event, whole each time.
#[test]
fn the_facts_of_a_turn_reach_the_run_as_an_event() {
    let shared = shared_with_plugin(true);
    let meta = BTreeMap::from([
        (
            "claude:subagents".to_owned(),
            json!([{"agent_id": "a1", "agent_type": "explore"}]),
        ),
        (
            "claude:compactions".to_owned(),
            json!([{"trigger": "auto"}]),
        ),
    ]);
    shared.tell(ClaudeEvent::TurnMeta(meta));
    shared.tell(ClaudeEvent::TurnMeta(BTreeMap::new()));
    let events: Vec<_> = shared.events.lock().unwrap().drain(..).collect();
    assert_eq!(events.len(), 1, "an empty report says nothing: {events:?}");
    let facts = ai6::TurnFacts::of(&events[0]).expect("a facts event");
    assert_eq!(facts.subagents[0].agent_type.as_deref(), Some("explore"));
    assert_eq!(facts.compactions[0].trigger.as_deref(), Some("auto"));
}

#[test]
fn the_hook_plugin_is_off_by_default_and_turning_it_on_is_a_weakening() {
    let handler = |text: &str| ClaudeHandler::try_from(config(text)).unwrap();
    assert!(!ClaudeConfig::default().hook_plugin);
    assert!(handler("").weakenings().unwrap().is_empty());
    let on = handler("hook_plugin = true").weakenings().unwrap();
    assert_eq!(on.len(), 1, "{on:?}");
    assert_eq!(on[0].path, "hook_plugin", "{on:?}");
}

/// Claude Code reports each retry of a gateway's refusal as `system`/`api_retry`; a token-cap
/// refusal ends the turn at the first one, and a transient error is left to its retries.
#[test]
fn a_token_cap_refusal_in_a_retry_fails_the_turn_once_with_the_gateways_words() {
    let words = "400 Request rejected: Current cap is 300000 tokens";
    let capped = json!({
        "type": "system",
        "subtype": "api_retry",
        "attempt": 10,
        "max_retries": 300,
        "error_status": 400,
        "error": words,
    });
    let event = decoded(&capped, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(event.text.as_deref(), Some(words));

    let transient = json!({
        "type": "system",
        "subtype": "api_retry",
        "attempt": 1,
        "max_retries": 300,
        "error_status": 529,
        "error": "overloaded",
    });
    assert_eq!(decoded(&transient, b"{}".to_vec()).unwrap().kind, "system");
}

#[test]
fn an_ordinary_error_result_is_not_mistaken_for_a_limit() {
    let value = json!({
        "type": "result",
        "is_error": true,
        "result": "Tool call failed"
    });
    let event = decoded(&value, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(event.text.as_deref(), Some("Tool call failed"));
    assert_eq!(event.limit, None);
}

/// As Claude Code 2.1.316 writes them. One that never logged in reaches no model and still
/// says `success`; an interrupted turn has no `result` at all, only `errors`.
#[test]
fn a_result_reporting_an_error_does_not_complete_the_turn() {
    let not_logged_in = json!({
        "type": "result",
        "subtype": "success",
        "is_error": true,
        "result": "Not logged in \u{b7} Please run /login",
        "stop_reason": "stop_sequence",
        "terminal_reason": "api_error",
        "session_id": "c75d9e6e-f5fe-45d2-b05d-f2c88f0d132b",
        "total_cost_usd": 0,
    });
    let event = decoded(&not_logged_in, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(
        event.text.as_deref(),
        Some("Not logged in \u{b7} Please run /login")
    );

    let interrupted = json!({
        "type": "result",
        "subtype": "error_during_execution",
        "is_error": true,
        "result": null,
        "errors": ["[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=null"],
        "terminal_reason": "aborted_streaming",
        "stop_reason": null,
        "session_id": "b46e80da-b2eb-4336-b717-a18df95b965b",
    });
    let event = decoded(&interrupted, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "failed");
    assert!(event.text.unwrap().contains("ede_diagnostic"));

    let done = json!({"type": "result", "subtype": "success", "is_error": false, "result": "ok"});
    assert_eq!(decoded(&done, b"{}".to_vec()).unwrap().kind, "completed");
}

/// The shape Claude Code 2.1 prints for a finished turn. The field names follow its
/// stream-json output; the figures are invented.
fn result_with_usage() -> Value {
    json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": "done",
        "session_id": "claude-session-7",
        "total_cost_usd": 0.0123456,
        "usage": {
            "input_tokens": 12,
            "output_tokens": 345,
            "cache_creation_input_tokens": 6789,
            "cache_read_input_tokens": 101112
        }
    })
}

#[test]
fn a_result_reports_tokens_and_cost_as_running_totals() {
    let event = decoded(&result_with_usage(), b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "completed");
    let spend = event.report.unwrap().spend.unwrap();
    assert_eq!(
        (
            spend.input,
            spend.output,
            spend.cache_read,
            spend.cache_write,
            spend.cost_micro_usd
        ),
        (12, 345, 101_112, 6_789, Some(12_346))
    );
}

#[test]
fn only_a_result_carries_usage_and_a_cost_alone_is_enough() {
    let assistant = json!({ "type": "assistant", "usage": { "input_tokens": 5 } });
    assert_eq!(spend_of(&assistant), None);
    let bare = json!({ "type": "result", "result": "ok" });
    assert_eq!(spend_of(&bare), None);
    let cost_only = json!({ "type": "result", "total_cost_usd": 1.5 });
    let usage = spend_of(&cost_only).unwrap();
    assert_eq!((usage.input, usage.cost_micro_usd), (0, Some(1_500_000)));
}

#[test]
fn a_429_that_states_its_wait_carries_it_as_retry_after() {
    let (limit, _) = decode_limit(&json!({
        "type": "result",
        "is_error": true,
        "api_error_status": 429,
        "result": "API Error: Request rejected (429) - quota exceeded, retry after 90 seconds",
    }))
    .expect("a limit");
    assert_eq!(limit.retry_after, Some(std::time::Duration::from_secs(90)));
}

#[test]
fn a_limit_error_result_keeps_its_usage() {
    let mut value = result_with_usage();
    value["is_error"] = json!(true);
    value["result"] = json!("Claude AI usage limit reached|1790000000");
    let event = decoded(&value, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    assert_eq!(event.report.unwrap().spend.unwrap().output, 345);
}

#[test]
fn claude_code_learns_its_usage_only_from_a_turn() {
    let handler = ClaudeHandler::try_from(ClaudeConfig::default()).unwrap();
    let support = handler.usage_support().unwrap();
    assert!(support.needs_turn, "a Station never asks it to read one");
    assert!(!support.needs_session);
    assert!(support.spend);
    assert_eq!(support.sources, [UsageSource::Reported]);
}

#[test]
fn a_spend_ceiling_is_passed_as_max_budget_usd() {
    let mut argv = vec!["claude".to_owned()];
    add_budget(&mut argv, Some(2_500_007));
    assert_eq!(argv[1..], ["--max-budget-usd", "2.500007"]);
    let mut none = vec!["claude".to_owned()];
    add_budget(&mut none, None);
    assert_eq!(none.len(), 1);
}
