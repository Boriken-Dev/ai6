//! The models, efforts, modes and threads Codex lists.

use super::*;

#[test]
fn codexs_usage_is_read_with_no_turn_and_a_codex_that_cannot_run_is_an_error_not_an_empty_report() {
    let config = CodexConfig {
        executable: "ai6-no-such-codex".to_owned(),
        ..CodexConfig::default()
    };
    let handler = CodexHandler::try_from(config).unwrap();
    let support = handler.usage_support().unwrap();
    assert!(!support.needs_turn && !support.needs_session);
    assert_eq!(support.sources, [UsageSource::Reported]);
    assert!(handler.usage(Default::default()).is_err());
}

#[test]
fn the_models_codex_lists_are_read_from_model_list_and_hidden_ones_are_left_out() {
    let answer = json!({"id": 2, "result": {"data": [
        {"id": "gpt-6.1-sol", "model": "gpt-6.1-sol", "displayName": "GPT-6.1-Sol",
         "description": "Latest workhorse model", "hidden": false, "isDefault": true,
         "supportedReasoningEfforts": [
             {"reasoningEffort": "low", "description": "Fast"},
             {"reasoningEffort": "high", "description": "Deep"}]},
        {"id": "internal", "model": "internal", "hidden": true},
        {"id": "gpt-6-astra", "displayName": "Astra",
         "supportedReasoningEfforts": [{"reasoningEffort": "high"}, {"reasoningEffort": "xhigh"}]}
    ]}});
    let models = models_of(&Reply::deserialize(answer).unwrap());
    let listed = models.value().expect("the models are known");
    let ids: Vec<_> = listed.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["gpt-6.1-sol", "gpt-6-astra"]);
    assert_eq!(listed[0].name.as_deref(), Some("GPT-6.1-Sol"));
    assert_eq!(listed[0].efforts, ["low", "high"]);
    let efforts = efforts_of(&models);
    let ids: Vec<_> = efforts
        .value()
        .unwrap()
        .iter()
        .map(|choice| choice.id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["low", "high", "xhigh"],
        "each once, in order of appearance"
    );
}

#[test]
fn a_list_with_no_model_to_choose_is_unknown_and_says_which() {
    for (data, why) in [
        (json!([]), "is empty"),
        (json!([{"id": "internal", "hidden": true}]), "is empty"),
        (json!([{"displayName": "no id"}]), "1 read"),
    ] {
        let models =
            models_of(&Reply::deserialize(json!({"id": 2, "result": {"data": data}})).unwrap());
        assert!(
            matches!(&models, Answer::Unknown { reason } if reason.contains(why)),
            "{models:?}"
        );
    }
}

#[test]
fn an_answer_without_data_is_unknown_never_empty() {
    let answer = json!({"id": 2, "error": {"code": -32601, "message": "no such method"}});
    let models = models_of(&Reply::deserialize(answer).unwrap());
    assert!(
        matches!(&models, Answer::Unknown { reason } if !reason.is_empty()),
        "{models:?}"
    );
    assert!(matches!(efforts_of(&models), Answer::Unknown { .. }));
}

#[test]
fn the_threads_codex_lists_are_sessions_and_a_next_page_says_the_list_is_cut() {
    let answer = json!({"id": 3, "result": {"data": [
        {"id": "0195-a", "preview": "Fix the leak", "cwd": "/work", "updatedAt": 1770000000},
        {"id": "0195-b", "name": "Named", "preview": "ignored", "updatedAt": "2026-11-01T10:00:00Z"},
        {"preview": "no id: not a session"}
    ], "nextCursor": "more"}});
    let sessions = sessions_of(&ThreadList::deserialize(answer).unwrap(), Some("0.166.0"));
    let list = sessions.value().expect("the threads are known");
    assert_eq!(list.sessions.len(), 2);
    assert_eq!(list.sessions[0].title.as_deref(), Some("Fix the leak"));
    assert_eq!(list.sessions[0].directory.as_deref(), Some("/work"));
    assert_eq!(list.sessions[0].updated_at.as_deref(), Some("1770000000"));
    assert_eq!(list.sessions[1].title.as_deref(), Some("Named"));
    assert!(list.incomplete.is_some());

    let answer = json!({"id": 3, "result": {"data": [], "nextCursor": null}});
    let whole = sessions_of(&ThreadList::deserialize(answer).unwrap(), None);
    assert_eq!(whole.value().unwrap().incomplete, None);
}

#[test]
fn a_codex_that_does_not_list_threads_is_unknown_with_its_version() {
    let refused = json!({"error": {"code": -32600, "message": "unknown variant `thread/list`"}});
    let sessions = sessions_of(&ThreadList::deserialize(refused).unwrap(), Some("0.100.0"));
    match sessions {
        Answer::Unknown { reason } => {
            assert!(reason.contains("Codex 0.100.0"), "{reason}");
            assert!(reason.contains("unknown variant"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_codex_has_no_such_thing_as_is_declared_and_its_modes_are_the_adapters() {
    let options = start_options_of(
        Answer::known(vec![ModelInfo {
            id: "m".to_owned(),
            name: None,
            description: None,
            efforts: vec!["low".to_owned()],
        }]),
        Answer::NotSupported,
    );
    assert_eq!(options.config, Answer::NotSupported);
    let modes: Vec<_> = options
        .modes
        .value()
        .unwrap()
        .iter()
        .map(|choice| choice.id.as_str())
        .collect();
    assert_eq!(modes, ["manual", "accept_edits", "auto", "plan", "bypass"]);
    assert_eq!(options.sessions, Answer::NotSupported);
    assert!(options.efforts.is_known());
}

#[test]
fn a_codex_that_cannot_run_has_unknown_models_efforts_and_sessions_and_its_declared_modes() {
    let config = CodexConfig {
        executable: "ai6-no-such-codex".to_owned(),
        ..CodexConfig::default()
    };
    let options = CodexHandler::try_from(config)
        .unwrap()
        .start_options(Default::default())
        .unwrap();
    assert!(
        matches!(options.models, Answer::Unknown { .. }),
        "{options:?}"
    );
    assert!(matches!(options.efforts, Answer::Unknown { .. }));
    assert!(matches!(options.sessions, Answer::Unknown { .. }));
    assert!(options.modes.is_known());
    assert_eq!(options.config, Answer::NotSupported);
}

/// Against the real Codex on this machine, with an empty `CODEX_HOME`, no login and no
/// network: the app server answers `model/list` from its own catalog. Run with
/// `AI6_TEST_LIVE_HARNESSES=1`.
#[test]
#[ignore = "needs Codex installed; set AI6_TEST_LIVE_HARNESSES=1 and run with --ignored"]
fn live_codex_lists_models_with_no_login_and_no_turn() {
    assert!(
        std::env::var_os("AI6_TEST_LIVE_HARNESSES").is_some(),
        "set AI6_TEST_LIVE_HARNESSES=1"
    );
    let home = tempfile::tempdir().unwrap();
    let environment = BTreeMap::from([
        ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
        (
            "SYSTEMROOT".to_owned(),
            std::env::var("SYSTEMROOT").unwrap_or_default(),
        ),
        ("HOME".to_owned(), home.path().display().to_string()),
        ("USERPROFILE".to_owned(), home.path().display().to_string()),
        ("APPDATA".to_owned(), home.path().display().to_string()),
        ("LOCALAPPDATA".to_owned(), home.path().display().to_string()),
        (
            "CODEX_HOME".to_owned(),
            home.path().join(".codex").display().to_string(),
        ),
        ("HTTPS_PROXY".to_owned(), "http://127.0.0.1:9".to_owned()),
    ]);
    std::fs::create_dir_all(home.path().join(".codex")).unwrap();
    let handler = CodexHandler::try_from(CodexConfig::default()).unwrap();
    let options = handler.start_options(environment).unwrap();
    let models = options
        .models
        .value()
        .unwrap_or_else(|| panic!("{options:?}"));
    assert!(!models.is_empty(), "{options:?}");
    assert!(
        options.sessions.is_known(),
        "thread/list answers with no login: {options:?}"
    );
}
