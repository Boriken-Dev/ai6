//! Limits, quota windows, token usage and the errors that are limits.

use super::*;

#[test]
fn a_usage_limit_error_becomes_a_limit_with_the_reset_it_names() {
    let message = json!({
        "method": "error",
        "params": {
            "error": {
                "message": "You've hit your usage limit.",
                "codexErrorInfo": "usageLimitExceeded",
                "resetsAt": 1_790_000_000
            },
            "willRetry": false
        }
    });
    let event = decoded(&message, None).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    assert_eq!(event.text.as_deref(), Some("You've hit your usage limit."));
    let limit = event.limit.unwrap();
    assert_eq!(limit.resets_at, Some(1_790_000_000));
    assert_eq!(limit.kind, Some(LimitKind::UsageQuota));
    assert_eq!(limit.continuable, Some(true));
}

#[test]
fn a_rate_limit_error_is_a_rate_limit_that_another_account_meets_differently() {
    let message = json!({
        "method": "error",
        "params": { "error": {
            "message": "too many requests, try again in 90 seconds",
            "codexErrorInfo": "rate_limit_exceeded"
        } }
    });
    let limit = decoded(&message, None).unwrap().limit.unwrap();
    assert_eq!(limit.kind, Some(LimitKind::RateLimit));
    assert!(limit.can_continue());
}

#[test]
fn a_failed_turn_with_a_usage_limit_uses_the_exhausted_window_for_the_reset() {
    let snapshot = json!({
        "method": "account/rateLimits/updated",
        "params": { "rateLimits": {
            "primary": { "usedPercent": 100.0, "windowDurationMins": 300, "resetsAt": 1_790_000_000 },
            "secondary": { "usedPercent": 40.0, "windowDurationMins": 10_080, "resetsAt": 1_790_500_000 }
        } }
    });
    let hint = exhausted_window(&read_message(&snapshot)).unwrap();
    assert_eq!(hint.bucket.as_deref(), Some("codex:five_hour"));

    let failed = json!({
        "method": "turn/completed",
        "params": { "turn": { "status": "failed", "error": {
            "message": "usage limit",
            "codexErrorInfo": "usage_limit_exceeded"
        } } }
    });
    let event = decoded(&failed, Some(&hint)).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    let limit = event.limit.unwrap();
    assert_eq!(limit.resets_at, Some(1_790_000_000));
    assert_eq!(limit.bucket.as_deref(), Some("codex:five_hour"));
    assert_eq!(
        decoded(&failed, None).unwrap().limit.unwrap().resets_at,
        None
    );
}

#[test]
fn every_rate_limit_snapshot_reports_its_windows_as_quota() {
    let snapshot = json!({
        "method": "account/rateLimits/updated",
        "params": { "rateLimits": {
            "primary": { "usedPercent": 42.5, "windowDurationMins": 300, "resetsAt": 1_790_000_000 },
            "secondary": { "usedPercent": 40.0, "windowDurationMins": 10_080, "resetsAt": 1_790_500_000 }
        } }
    });
    let event = decoded(&snapshot, None).unwrap();
    assert_eq!(event.kind, "account/rateLimits/updated");
    let quota = event.report.unwrap().buckets;
    assert_eq!(
        quota
            .iter()
            .map(|bucket| (
                bucket.id.as_str(),
                UsageReport::fraction_permille(bucket),
                bucket.refill.clone()
            ))
            .collect::<Vec<_>>(),
        [
            (
                "codex:five_hour",
                Some(425),
                Refill::FixedWindow {
                    length: Some(std::time::Duration::from_secs(300 * 60)),
                    resets_at: Some(1_790_000_000)
                }
            ),
            (
                "codex:weekly",
                Some(400),
                Refill::FixedWindow {
                    length: Some(std::time::Duration::from_secs(10_080 * 60)),
                    resets_at: Some(1_790_500_000)
                }
            ),
        ]
    );
    let partial = json!({
        "method": "account/rateLimits/updated",
        "params": { "rateLimits": { "primary": { "usedPercent": 99.0, "resetsAt": 1 } } }
    });
    let quota = decoded(&partial, None).unwrap().report.unwrap().buckets;
    assert_eq!(quota.len(), 1);
    assert_eq!(
        quota[0].id, "codex:primary",
        "an unnamed window keeps its position"
    );
    assert_eq!(UsageReport::fraction_permille(&quota[0]), Some(990));
    let other = json!({ "method": "turn/completed", "params": {} });
    assert!(decoded(&other, None).unwrap().report.is_none());
}

/// A loopback server that answers one request with `body` as JSON.
fn serves_once(body: &'static str) -> (String, thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line.trim_end().is_empty() {
                break;
            }
        }
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    (address, served)
}

#[test]
fn a_codex_turn_and_an_account_read_report_the_same_window_names() {
    let (endpoint, served) = serves_once(
        r#"{"plan_type":"plus","rate_limit":{"allowed":true,
                "primary_window":{"used_percent":17,"limit_window_seconds":18000,"reset_at":1790000000},
                "secondary_window":{"used_percent":42.5,"limit_window_seconds":604800,"reset_at":1790500000}},
              "additional_rate_limits":[{"limit_name":"Spark","metered_feature":"spark",
                "rate_limit":{"allowed":true,
                  "primary_window":{"used_percent":3,"limit_window_seconds":18000,"reset_at":1790000000}}}]}"#,
    );
    let home = tempfile::tempdir().unwrap();
    let login = r#"{"tokens":{"access_token":"opaque-token","account_id":"acct"}}"#;
    let credentials: coqui_acp_api::Credentials = [("auth_file", login)].into_iter().collect();
    let grant = coqui_acp_api::AccountGrant::new("team/a", "codex-chatgpt")
        .credentials(credentials)
        .state_dir(home.path().to_string_lossy());
    let options = coqui_acp_codex::account_usage::ReadOptions::new().endpoint(endpoint);
    let account = coqui_acp_codex::account_usage::read_limits(&grant, &options)
        .expect("the account is read");
    served.join().unwrap();
    let account: Vec<String> = account
        .buckets
        .into_iter()
        .map(|bucket| bucket.id)
        .collect();

    // The same windows as a turn's `account/rateLimits/updated` notifications report them: the
    // default limit names none, an additional limit names itself.
    let turn: Vec<String> = [
        json!({
            "method": "account/rateLimits/updated",
            "params": { "rateLimits": {
                "primary": { "usedPercent": 17, "windowDurationMins": 300, "resetsAt": 1_790_000_000 },
                "secondary": { "usedPercent": 42.5, "windowDurationMins": 10_080, "resetsAt": 1_790_500_000 }
            } }
        }),
        json!({
            "method": "account/rateLimits/updated",
            "params": { "rateLimits": {
                "limitId": "spark",
                "primary": { "usedPercent": 3, "windowDurationMins": 300, "resetsAt": 1_790_000_000 }
            } }
        }),
    ]
    .iter()
    .flat_map(|message| decode_quota(&read_message(message)))
    .map(|bucket| bucket.id)
    .collect();
    assert_eq!(
        account,
        ["codex:five_hour", "codex:weekly", "spark:five_hour"]
    );
    assert_eq!(turn, account);
}

#[test]
fn a_usage_snapshot_below_the_limit_and_other_errors_are_not_limits() {
    let below = json!({
        "method": "account/rateLimits/updated",
        "params": { "rateLimits": { "primary": { "usedPercent": 99.0, "resetsAt": 1 } } }
    });
    assert_eq!(exhausted_window(&read_message(&below)), None);
    let other = json!({
        "method": "error",
        "params": { "error": { "message": "boom", "codexErrorInfo": "internalServerError" } }
    });
    let event = decoded(&other, None).unwrap();
    assert_eq!(event.kind, "error");
    assert_eq!(event.limit, None);
}

fn error_with(info: &str) -> Value {
    json!({
        "method": "error",
        "params": { "error": { "message": "words of the server", "codexErrorInfo": info } }
    })
}

#[test]
fn an_unauthorized_codex_error_marks_the_account_sign_in_needed() {
    let message = json!({
        "method": "error",
        "params": { "error": {
            "message": "401 Unauthorized",
            "codexErrorInfo": "unauthorized"
        } }
    });
    let event = decoded(&message, None).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    let limit = event.limit.unwrap();
    assert!(ai6::needs_sign_in(&limit), "{limit:?}");
    assert_eq!(limit.text.as_deref(), Some("401 Unauthorized"));
    // The login is refused whatever kinds the account's limits are read as.
    let none = driver_event_for(&message, None, &[]);
    assert!(none.limit.as_ref().is_some_and(ai6::needs_sign_in));
}

#[test]
fn a_server_overload_fails_the_turn_and_limits_no_account() {
    for info in [
        "serverOverloaded",
        "flexUnavailable",
        "policyCapacityUnavailable",
    ] {
        let event = decoded(&error_with(info), None).unwrap();
        assert_eq!(event.kind, "failed", "{info}");
        assert_eq!(event.text.as_deref(), Some("words of the server"), "{info}");
        assert_eq!(event.limit, None, "{info}");
    }
    let turn = json!({
        "method": "turn/failed",
        "params": { "error": { "message": "busy", "codexErrorInfo": "serverOverloaded" } }
    });
    let event = decoded(&turn, None).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(event.limit, None);
}

#[test]
fn an_overload_codex_will_retry_is_left_to_codex_and_only_the_last_fails_the_turn() {
    for info in [
        "serverOverloaded",
        "flexUnavailable",
        "policyCapacityUnavailable",
    ] {
        let retrying = json!({
            "method": "error",
            "params": {
                "error": { "message": "words of the server", "codexErrorInfo": info },
                "willRetry": true
            }
        });
        let event = decoded(&retrying, None).unwrap();
        assert_eq!(event.kind, "error", "{info}: Codex retries it itself");
        assert_eq!(event.limit, None, "{info}");
        let last = json!({
            "method": "error",
            "params": {
                "error": { "message": "words of the server", "codexErrorInfo": info },
                "willRetry": false
            }
        });
        let event = decoded(&last, None).unwrap();
        assert_eq!(event.kind, "failed", "{info}");
        assert_eq!(event.text.as_deref(), Some("words of the server"), "{info}");
    }
}

#[test]
fn only_the_kinds_the_setting_lists_limit_the_account() {
    let usage = error_with("usageLimitExceeded");
    let rate = error_with("rateLimitExceeded");
    let only_usage = [CodexLimitKind::UsageQuota];
    assert!(driver_event_for(&usage, None, &only_usage).limit.is_some());
    let unlisted = driver_event_for(&rate, None, &only_usage);
    assert_eq!(unlisted.limit, None, "a rate limit is no limit here");
    assert_eq!(unlisted.cap_refusal, None, "and fails nothing either");
    assert!(
        driver_event_for(&rate, None, &limits::default_kinds())
            .limit
            .is_some()
    );
}

#[test]
fn a_token_cap_refusal_that_will_retry_fails_the_turn_with_the_gateways_words() {
    let words = "400 Request rejected: Current cap is 300000 tokens";
    let capped = json!({
        "method": "error",
        "params": {
            "error": { "message": words, "codexErrorInfo": "badRequest" },
            "willRetry": true
        }
    });
    let event = decoded(&capped, None).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(event.text.as_deref(), Some(words));
    let transient = json!({
        "method": "error",
        "params": {
            "error": { "message": "stream disconnected", "codexErrorInfo": "other" },
            "willRetry": true
        }
    });
    assert_eq!(decoded(&transient, None).unwrap().kind, "error");
}

/// The `thread/tokenUsage/updated` notification as the app-server protocol's schema
/// describes it; the figures are invented.
fn token_usage_notification() -> Value {
    json!({
        "method": "thread/tokenUsage/updated",
        "params": {
            "threadId": "thread-1",
            "turnId": "turn-1",
            "tokenUsage": {
                "total": { "totalTokens": 9000, "inputTokens": 8000, "cachedInputTokens": 3000,
                           "outputTokens": 1000, "reasoningOutputTokens": 200 },
                "last": { "totalTokens": 1500, "inputTokens": 1200, "cachedInputTokens": 700,
                          "outputTokens": 300, "reasoningOutputTokens": 50 },
                "modelContextWindow": 272000
            }
        }
    })
}

#[test]
fn a_token_usage_notification_reports_the_last_request_as_an_addition() {
    let event = decoded(&token_usage_notification(), None).unwrap();
    assert_eq!(event.kind, "thread/tokenUsage/updated");
    let spend = event.report.unwrap().spend.unwrap();
    assert_eq!(
        (
            spend.input,
            spend.output,
            spend.cache_read,
            spend.cache_write
        ),
        (500, 300, 700, 0)
    );
    assert_eq!(spend.cost_micro_usd, None, "Codex reports no cost");
}

#[test]
fn other_notifications_and_a_total_without_last_carry_no_usage() {
    let delta = json!({ "method": "item/agentMessage/delta", "params": { "delta": "hi" } });
    assert!(decoded(&delta, None).unwrap().report.is_none());
    let total_only = json!({
        "method": "thread/tokenUsage/updated",
        "params": { "tokenUsage": { "total": { "totalTokens": 1 } } }
    });
    assert!(decoded(&total_only, None).unwrap().report.is_none());
}
