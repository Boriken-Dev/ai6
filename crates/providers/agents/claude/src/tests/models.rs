//! The models, efforts and modes Claude Code lists, and the one-line probe of a model.

use super::*;

/// Claude Code 2.1.316's answer to `initialize`, cut to what the listing reads, with the
/// `account` it also carries: that is never read.
fn initialize_answer() -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "ai6-models",
            "response": {
                "account": {"email": "someone@example.invalid"},
                "models": [
                    {"value": "default", "resolvedModel": "claude-opus-5-5",
                     "displayName": "Default (recommended)",
                     "description": "Use the default model", "supportsEffort": true},
                    {"value": "claude-haiku-5-5", "resolvedModel": "claude-haiku-5-5",
                     "displayName": "Haiku"},
                    {"value": "opus", "displayName": "Opus", "supportsEffort": true,
                     "supportedEffortLevels": ["low", "high"]},
                    {"displayName": "no value: not a model"}
                ]
            }
        }
    })
}

#[test]
fn the_models_claude_code_lists_are_read_from_its_initialize_answer() {
    let answer = models_of(&InitializeAnswer::deserialize(initialize_answer()).unwrap());
    let models = answer.value().expect("the models are known");
    let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["default", "claude-haiku-5-5", "opus"]);
    assert_eq!(models[0].name.as_deref(), Some("Default (recommended)"));
    assert_eq!(
        models[0].description.as_deref(),
        Some("Use the default model (resolves to claude-opus-5-5)")
    );
    assert_eq!(models[1].description, None, "an id that resolves to itself");
    assert!(
        !format!("{answer:?}").contains("someone@example"),
        "the account is never read"
    );
}

#[test]
fn a_model_lists_the_efforts_it_takes_and_none_where_it_takes_none() {
    let answer = models_of(&InitializeAnswer::deserialize(initialize_answer()).unwrap());
    let models = answer.value().unwrap();
    assert_eq!(
        models[0].efforts, EFFORTS,
        "it says it takes effort and names no levels: the command line's own"
    );
    assert!(models[1].efforts.is_empty(), "it does not take effort");
    assert_eq!(models[2].efforts, ["low", "high"], "the levels it names");
}

#[test]
fn an_answer_without_models_or_a_refusal_is_unknown_never_empty() {
    for answer in [
        json!({"type": "control_response", "response": {"subtype": "error", "request_id": "ai6-models"}}),
        json!({"type": "control_response", "response": {"subtype": "success", "response": {"commands": []}}}),
    ] {
        let models = models_of(&InitializeAnswer::deserialize(answer).unwrap());
        assert!(
            matches!(&models, Answer::Unknown { reason } if !reason.is_empty()),
            "{models:?}"
        );
    }
}

#[test]
fn a_list_with_no_model_in_it_is_unknown_and_says_which() {
    for (models, why) in [
        (json!([]), "is empty"),
        (
            json!([{"displayName": "no value"}, {"value": " "}]),
            "2 read",
        ),
    ] {
        let answer = json!({"type": "control_response", "response": {"subtype": "success",
            "response": {"models": models}}});
        let models = models_of(&InitializeAnswer::deserialize(answer).unwrap());
        assert!(
            matches!(&models, Answer::Unknown { reason } if reason.contains(why)),
            "{models:?}"
        );
    }
}

#[test]
fn what_the_command_line_takes_is_known_and_what_claude_code_has_no_such_thing_as_is_declared() {
    let options = start_options_of(Answer::unknown("it did not answer"));
    assert!(matches!(&options.models, Answer::Unknown { reason } if reason == "it did not answer"));
    let efforts: Vec<_> = options
        .efforts
        .value()
        .unwrap()
        .iter()
        .map(|choice| choice.id.as_str())
        .collect();
    assert_eq!(efforts, ["low", "medium", "high", "xhigh", "max"]);
    let modes: Vec<_> = options
        .modes
        .value()
        .unwrap()
        .iter()
        .map(|choice| choice.id.as_str())
        .collect();
    assert_eq!(modes, ["manual", "accept_edits", "auto", "plan", "bypass"]);
    assert_eq!(options.config, Answer::NotSupported);
    assert_eq!(options.sessions, Answer::NotSupported);
}

#[test]
fn a_claude_code_that_cannot_run_has_unknown_models_and_the_rest_as_declared() {
    let config = ClaudeConfig {
        executable: "ai6-no-such-claude".to_owned(),
        ..ClaudeConfig::default()
    };
    let options = ClaudeHandler::try_from(config)
        .unwrap()
        .start_options(BTreeMap::new())
        .unwrap();
    assert!(
        matches!(options.models, Answer::Unknown { .. }),
        "{options:?}"
    );
    assert!(options.efforts.is_known() && options.modes.is_known());
    assert_eq!(options.sessions, Answer::NotSupported);
}

/// Against the real Claude Code on this machine, with no login and no network: the harness
/// answers `initialize` before any turn. Run with `AI6_TEST_LIVE_HARNESSES=1`.
#[test]
#[ignore = "needs Claude Code installed; set AI6_TEST_LIVE_HARNESSES=1 and run with --ignored"]
fn live_claude_code_lists_models_with_no_login_and_no_turn() {
    assert!(
        std::env::var_os("AI6_TEST_LIVE_HARNESSES").is_some(),
        "set AI6_TEST_LIVE_HARNESSES=1"
    );
    let home = tempfile::tempdir().unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    let environment = BTreeMap::from([
        ("PATH".to_owned(), path),
        (
            "SYSTEMROOT".to_owned(),
            std::env::var("SYSTEMROOT").unwrap_or_default(),
        ),
        ("HOME".to_owned(), home.path().display().to_string()),
        ("USERPROFILE".to_owned(), home.path().display().to_string()),
        ("APPDATA".to_owned(), home.path().display().to_string()),
        ("LOCALAPPDATA".to_owned(), home.path().display().to_string()),
        (
            "CLAUDE_CONFIG_DIR".to_owned(),
            home.path().join(".claude").display().to_string(),
        ),
        ("ANTHROPIC_API_KEY".to_owned(), "dummy-not-a-key".to_owned()),
        (
            "ANTHROPIC_BASE_URL".to_owned(),
            "http://127.0.0.1:9".to_owned(),
        ),
    ]);
    let handler = ClaudeHandler::try_from(ClaudeConfig::default()).unwrap();
    let options = handler.start_options(environment).unwrap();
    let models = options
        .models
        .value()
        .unwrap_or_else(|| panic!("{options:?}"));
    assert!(models.iter().any(|model| model.id == "opus"), "{options:?}");
}

/// A stand-in `claude` that reads the one-line user message and prints `result` as its answer.
#[cfg(unix)]
fn fake_claude(dir: &std::path::Path, result: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("claude-check-fixture");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nread line\ncase \"$line\" in *ready*) ;; *) exit 2 ;; esac\n\
                 echo \"$@\" > \"$AI6_FAKE_ARGS\"\n\
                 echo '{{\"type\":\"system\",\"subtype\":\"init\"}}'\n{result}\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
fn checked(result: &str, model: Option<&str>) -> (Option<String>, String) {
    let dir = tempfile::tempdir().unwrap();
    let executable = fake_claude(dir.path(), result);
    let args = dir.path().join("args");
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable,
        models_wait_ms: 10_000,
        ..ClaudeConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([
        (
            "AI6_FAKE_ARGS".to_owned(),
            args.to_string_lossy().into_owned(),
        ),
        (
            "ANTHROPIC_AUTH_TOKEN".to_owned(),
            "fake-check-key-0451".to_owned(),
        ),
    ]);
    let answer = handler
        .check_model(environment, model.map(str::to_owned))
        .unwrap();
    let given = std::fs::read_to_string(&args).unwrap_or_default();
    (answer, given)
}

#[cfg(unix)]
#[test]
fn a_model_that_answers_its_one_line_is_there_and_is_asked_by_name_for_one_turn() {
    let (answer, given) = checked(
        r#"echo '{"type":"result","subtype":"success","is_error":false,"result":"ready"}'"#,
        Some("local-27b"),
    );
    assert_eq!(answer, None);
    assert!(given.contains("--model local-27b"), "{given}");
    assert!(given.contains("--max-turns 1"), "{given}");
}

#[cfg(unix)]
#[test]
fn a_model_that_errors_or_never_answers_is_missing_and_the_reason_repeats_nothing_it_said() {
    let (answer, _) = checked(
        r#"echo "{\"type\":\"result\",\"is_error\":true,\"result\":\"bad key $ANTHROPIC_AUTH_TOKEN\"}""#,
        None,
    );
    let reason = answer.expect("an error result is a missing model");
    assert!(!reason.contains("fake-check-key-0451"), "{reason}");
    assert!(!reason.contains("bad key"), "{reason}");
    // No result line: the harness ends, and the reason says so.
    let (answer, _) = checked("exit 0", None);
    assert!(answer.unwrap().contains("ended without answering"));
}

#[test]
fn the_one_line_is_a_stream_json_user_message() {
    let line = serde_json::to_value(UserLine::new("hello")).unwrap();
    assert_eq!(
        line,
        json!({"type": "user", "message": {"role": "user", "content": "hello"}})
    );
}
