//! Threads held to no tool: what Codex still offers, and the refusals.

use super::*;

/// Codex 0.164.0's own answer with the settings this handler passed before the tool check.
const OFFERS_EXEC: &str =
    include_str!("../../tests/fixtures/codex-0.164.0/prompt-input-main.json");

/// Codex 0.164.0's answer with the settings it passes now: the model's catalog entry still
/// brings `functions.exec` and `functions.wait`.
const ANSWER_ONLY_PROMPT: &str =
    include_str!("../../tests/fixtures/codex-0.164.0/prompt-input-answer-only.json");

/// `codex mcp list --json` of Codex 0.164.0 for a user with one stdio server, `node_repl`,
/// alone and beside an assistant's `moneypenny`.
const MCP_LIST: &str = include_str!("../../tests/fixtures/codex-0.164.0/mcp-list.json");

#[test]
fn an_answer_only_thread_codex_still_gives_exec_and_wait_is_not_started() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-catalog-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([
        (
            "CODEX_FIXTURE_PROMPT_INPUT".to_owned(),
            ANSWER_ONLY_PROMPT.replace('\n', ""),
        ),
        (
            "CODEX_FIXTURE_FEATURES".to_owned(),
            include_str!("../../tests/fixtures/codex-0.164.0/features-list.txt").to_owned(),
        ),
        (
            "CODEX_FIXTURE_MCP_LIST".to_owned(),
            MCP_LIST.replace('\n', ""),
        ),
    ]);
    let refused = match handler.start(
        answer_only_start(environment),
        terminal.clone().into_object(),
    ) {
        Ok(_) => panic!("a thread offered functions.exec and functions.wait started"),
        Err(error) => error.to_string(),
    };
    assert!(
        refused.contains("functions.exec, functions.wait"),
        "{refused}"
    );
    let specs = terminal.specs.lock().unwrap();
    assert!(specs.iter().all(|spec| spec.argv[1] != "app-server"));
    let checked = specs
        .iter()
        .find(|spec| spec.argv.len() > 2 && spec.argv[1..3] == ["debug", "prompt-input"])
        .unwrap();
    let has = |setting: &str| checked.argv.iter().any(|argument| argument == setting);
    assert!(
        has("mcp_servers.node_repl.enabled=false") && has("features.code_mode_host=false"),
        "rendered with the user's server and the features off: {:?}",
        checked.argv
    );
    assert!(
        !checked
            .argv
            .iter()
            .any(|argument| argument.starts_with("features.incremental_tools")),
        "kept on, or prompt-input renders no tool"
    );
}

#[test]
fn the_users_mcp_servers_are_switched_off_on_the_app_server() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-user-servers-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([(
        "CODEX_FIXTURE_MCP_LIST".to_owned(),
        MCP_LIST.replace('\n', ""),
    )]);
    let run = handler
        .start(
            answer_only_start(environment),
            terminal.clone().into_object(),
        )
        .unwrap();
    run.close().unwrap();
    let specs = terminal.specs.lock().unwrap();
    let server = specs
        .iter()
        .find(|spec| spec.argv[1] == "app-server")
        .unwrap();
    assert!(
        server
            .argv
            .windows(2)
            .any(|pair| pair == ["-c", "mcp_servers.node_repl.enabled=false"]),
        "{:?}",
        server.argv
    );
}

#[test]
fn an_mcp_list_it_cannot_read_refuses_unless_warned() {
    for (index, output, found) in [
        (
            0,
            "Error: failed to load bootstrap configuration",
            "none of the user's is switched off",
        ),
        (
            1,
            "[{\"name\":\"we.ird\",\"enabled\":true}]",
            "\"we.ird\" of Codex's configuration cannot be switched off",
        ),
    ] {
        // An executable of its own, so the warned start reads its own list.
        let handler = CodexHandler::try_from(CodexConfig {
            executable: format!("codex-mcp-unread-fixture-{index}"),
            ..CodexConfig::default()
        })
        .unwrap();
        let mut environment =
            BTreeMap::from([("CODEX_FIXTURE_MCP_LIST".to_owned(), output.to_owned())]);
        let terminal = ProcessTerminal::new();
        let refused = match handler.start(
            answer_only_start(environment.clone()),
            terminal.clone().into_object(),
        ) {
            Ok(_) => panic!("{output}: started"),
            Err(error) => error.to_string(),
        };
        assert!(refused.contains(found), "{refused}");
        assert!(
            terminal
                .specs
                .lock()
                .unwrap()
                .iter()
                .all(|spec| spec.argv[1] != "app-server" && spec.argv[1] != "debug"),
            "refused before anything else ran"
        );
        environment.insert(TOOL_CHECK_ENV.to_owned(), "warn".to_owned());
        let run = handler
            .start(
                answer_only_start(environment),
                ProcessTerminal::new().into_object(),
            )
            .unwrap();
        let first = run.next_event(1_000).unwrap().unwrap();
        assert_eq!(first.kind, "weakened");
        let text = first.text.unwrap();
        assert!(text.contains(found), "{text}");
        run.close().unwrap();
    }
}

#[test]
fn an_answer_only_thread_offered_extra_tools_is_not_started() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-strict-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([(
        "CODEX_FIXTURE_PROMPT_INPUT".to_owned(),
        OFFERS_EXEC.replace('\n', ""),
    )]);
    let refused = match handler.start(
        answer_only_start(environment),
        terminal.clone().into_object(),
    ) {
        Ok(_) => panic!("a thread offered functions.exec started"),
        Err(error) => error.to_string(),
    };
    assert!(refused.contains("functions.exec"), "{refused}");
    let specs = terminal.specs.lock().unwrap();
    assert!(
        specs.iter().all(|spec| spec.argv[1] != "app-server"),
        "no app server was started"
    );
    let checked = specs
        .iter()
        .find(|spec| spec.argv.len() > 2 && spec.argv[1..3] == ["debug", "prompt-input"])
        .unwrap();
    assert!(
        checked
            .argv
            .ends_with(&["-c".to_owned(), "model=\"gpt-6.1-sol\"".to_owned()]),
        "what Codex offers depends on the model: {:?}",
        checked.argv
    );
}

#[test]
fn a_warned_thread_starts_and_reports_the_extra_tools_first() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-warn-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([
        (
            "CODEX_FIXTURE_PROMPT_INPUT".to_owned(),
            OFFERS_EXEC.replace('\n', ""),
        ),
        (TOOL_CHECK_ENV.to_owned(), "warn".to_owned()),
    ]);
    let run = handler
        .start(
            answer_only_start(environment),
            ProcessTerminal::new().into_object(),
        )
        .unwrap();
    let first = run.next_event(1_000).unwrap().unwrap();
    assert_eq!(first.kind, "weakened");
    let text = first.text.unwrap();
    assert!(
        text.contains("functions.exec") && text.contains("mcp__cua_repl.js"),
        "{text}"
    );
    run.close().unwrap();
}

#[test]
fn an_answer_only_thread_with_no_tool_passes_and_keeps_its_plumbing() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-pass-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let run = handler
        .start(
            answer_only_start(BTreeMap::new()),
            terminal.clone().into_object(),
        )
        .unwrap();
    run.close().unwrap();
    let specs = terminal.specs.lock().unwrap();
    let server = specs
        .iter()
        .find(|spec| spec.argv[1] == "app-server")
        .unwrap();
    assert!(
        server
            .argv
            .iter()
            .any(|a| a == "features.code_mode_host=false")
    );
    assert!(
        !server
            .argv
            .iter()
            .any(|a| a.starts_with("features.secret_auth_storage"))
    );
}

#[test]
fn the_feature_list_is_reused_only_for_the_same_codex_home_and_the_tools_rendered_every_time() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-cache-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    for home in ["C:\\agents\\one", "C:\\agents\\one", "C:\\agents\\two"] {
        let environment = BTreeMap::from([("CODEX_HOME".to_owned(), home.to_owned())]);
        // A `desk` thread: an answer-only one runs with a home of its own, whatever the
        // configured one is.
        let mut start = answer_only_start(environment);
        start.answer_only = false;
        let run = handler
            .start(start, terminal.clone().into_object())
            .unwrap();
        run.close().unwrap();
    }
    let specs = terminal.specs.lock().unwrap();
    let count = |command: &str| {
        specs
            .iter()
            .filter(|spec| spec.argv.get(1).map(String::as_str) == Some(command))
            .count()
    };
    assert_eq!(count("--version"), 3, "the version is asked every time");
    assert_eq!(
        count("features"),
        2,
        "another CODEX_HOME is another configuration"
    );
    assert_eq!(
        count("mcp"),
        2,
        "the MCP servers are reused with the features"
    );
    assert_eq!(
        count("debug"),
        3,
        "what Codex offers is rendered on every start"
    );
    assert_eq!(count("app-server"), 3);
}

#[test]
fn an_answer_only_thread_carries_no_home_instructions() {
    let mission = "answer-only-home-instructions";
    let base =
        std::env::temp_dir().join(format!("ai6-codex-answer-only-{}", std::process::id()));
    let configured = base.join("configured");
    std::fs::create_dir_all(&configured).unwrap();
    std::fs::write(configured.join("AGENTS.md"), "HOME-INSTRUCTIONS").unwrap();
    std::fs::write(configured.join("AGENTS.override.md"), "HOME-OVERRIDE").unwrap();
    std::fs::write(configured.join("config.toml"), "model = \"home\"").unwrap();
    std::fs::write(configured.join("auth.json"), "{\"login\":true}").unwrap();
    let configured_text = configured.to_string_lossy().into_owned();
    let environment = BTreeMap::from([("CODEX_HOME".to_owned(), configured_text.clone())]);
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-cache-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let mut start = answer_only_start(environment);
    start.mission_id = mission.parse().unwrap();
    let run = handler
        .start(start, terminal.clone().into_object())
        .unwrap();
    let (server_home, copied) = {
        let specs = terminal.specs.lock().unwrap();
        assert!(!specs.is_empty());
        // The tool check's commands and the app server alike read the home Codex runs with.
        for spec in specs.iter() {
            let env = spec.env.as_ref().expect("the whole environment is given");
            let home = env.get("CODEX_HOME").expect("CODEX_HOME is set");
            assert_ne!(home, &configured_text, "{:?}", spec.argv);
            for name in ["AGENTS.md", "AGENTS.override.md", "config.toml"] {
                assert!(
                    !Path::new(home).join(name).exists(),
                    "{name} in the home of {:?}",
                    spec.argv
                );
            }
        }
        let server = specs
            .iter()
            .find(|spec| spec.argv[1] == "app-server")
            .unwrap();
        assert!(
            server
                .argv
                .windows(2)
                .any(|pair| pair == ["-c", "cli_auth_credentials_store=\"file\""]),
            "{:?}",
            server.argv
        );
        let home = server.env.as_ref().unwrap()["CODEX_HOME"].clone();
        let copied = std::fs::read_to_string(Path::new(&home).join("auth.json")).unwrap();
        (home, copied)
    };
    assert_eq!(
        copied, "{\"login\":true}",
        "the account's login, and only it, is in the home"
    );
    run.close().unwrap();
    assert!(
        !Path::new(&server_home).join("auth.json").exists(),
        "the login copy goes when the Run closes"
    );
    assert_eq!(
        std::fs::read_to_string(configured.join("AGENTS.md")).unwrap(),
        "HOME-INSTRUCTIONS",
        "the configured home is left as it was"
    );
    let _ = std::fs::remove_dir_all(&server_home);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_feature_list_with_lines_it_cannot_read_refuses_unless_warned() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-unread-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let features = "code_mode_host stable true\nWARNING: the plugin cache is stale";
    let mut environment =
        BTreeMap::from([("CODEX_FIXTURE_FEATURES".to_owned(), features.to_owned())]);
    let refused = match handler.start(
        answer_only_start(environment.clone()),
        ProcessTerminal::new().into_object(),
    ) {
        Ok(_) => panic!("a feature list with a line it cannot read was accepted"),
        Err(error) => error.to_string(),
    };
    assert!(refused.contains("plugin cache is stale"), "{refused}");
    environment.insert(TOOL_CHECK_ENV.to_owned(), "warn".to_owned());
    let run = handler
        .start(
            answer_only_start(environment),
            ProcessTerminal::new().into_object(),
        )
        .unwrap();
    let first = run.next_event(1_000).unwrap().unwrap();
    assert_eq!(first.kind, "weakened");
    assert!(first.text.unwrap().contains("not a feature"));
    run.close().unwrap();
}

#[test]
fn a_restricted_thread_that_uses_a_tool_is_ended() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-trip-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    for item in [
        "commandExecution",
        "fileChange",
        "webSearch",
        "mcpToolCall other",
    ] {
        let mut start = answer_only_start(BTreeMap::new());
        start.prompt = format!("item: {item}");
        let run = handler
            .start(start, ProcessTerminal::new().into_object())
            .unwrap();
        let events = until_end(&run);
        let last = events.last().expect("the Run ended");
        assert_eq!(last.kind, "failed", "{item}: {events:?}");
        let reason = last.text.as_deref().unwrap_or_default();
        assert!(reason.contains("restricted Codex thread used"), "{reason}");
        assert!(
            !events
                .iter()
                .any(|event| event.text.as_deref() == Some("after")),
            "nothing after the tool use is read: {events:?}"
        );
    }
}

#[test]
fn a_restricted_thread_may_call_its_own_servers_and_talk() {
    let nothing = Restriction::default();
    assert_eq!(
        forbidden_use(
            &read_message(&json!({"method":"item/started","params":{"item":{
                "type":"mcpToolCall","server":"moneypenny","tool":"board"}}})),
            &Restriction {
                servers: vec!["moneypenny".to_owned()],
                ..Restriction::default()
            }
        ),
        None
    );
    for kind in ["agentMessage", "reasoning", "userMessage"] {
        let message = json!({"method":"item/completed","params":{"item":{"type":kind}}});
        assert_eq!(
            forbidden_use(&read_message(&message), &nothing),
            None,
            "{kind}"
        );
    }
    let unknown = json!({"method":"item/started","params":{"item":{"type":"hologram"}}});
    assert!(
        forbidden_use(&read_message(&unknown), &nothing).is_some(),
        "an unknown item is a tool"
    );
    let question = json!({"id": 4, "method": "item/tool/requestUserInput", "params": {}});
    assert!(forbidden_use(&read_message(&question), &nothing).is_some());
    let refresh = json!({"id": 5, "method": "account/chatgptAuthTokens/refresh"});
    assert_eq!(
        forbidden_use(&read_message(&refresh), &nothing),
        None,
        "plumbing is not a tool"
    );
}

#[test]
fn scripts_admit_commands_and_only_with_directories_file_changes() {
    let item = |kind: &str| json!({"method":"item/started","params":{"item":{"type":kind}}});
    let mut mode = AssistantMode::moneypenny();
    mode.interpreters.push("python3".to_owned());
    let scripts = restriction(false, Some(&mode), None, false).unwrap();
    assert_eq!(
        forbidden_use(&read_message(&item("commandExecution")), &scripts),
        None
    );
    assert!(
        forbidden_use(&read_message(&item("fileChange")), &scripts).is_some(),
        "no directory to write"
    );
    assert!(forbidden_use(&read_message(&item("webSearch")), &scripts).is_some());
    mode.files.push("personal".to_owned());
    let files = restriction(false, Some(&mode), None, false).unwrap();
    assert_eq!(
        forbidden_use(&read_message(&item("fileChange")), &files),
        None
    );
    let approval = json!({"id": 3, "method": COMMAND_APPROVAL, "params": {}});
    assert!(
        forbidden_use(&read_message(&approval), &files).is_some(),
        "a thread that never asks has nothing to approve"
    );
}

#[test]
fn an_answer_only_app_server_has_no_mcp_server_at_all() {
    let argv = answer_only_argv("codex");
    assert_eq!(argv[..4], ["codex", "app-server", "-c", "mcp_servers={}"]);
    let (key, value) = argv[3].split_once('=').unwrap();
    let parsed: toml::Table = toml::from_str(&format!("{key} = {value}")).unwrap();
    assert!(parsed["mcp_servers"].as_table().unwrap().is_empty());
    assert_no_built_in_tools(&argv);
    assert!(
        argv.windows(2)
            .any(|pair| pair == ["-c", "project_doc_max_bytes=0"]),
        "the checkout's AGENTS.md is no input of an answer-only thread: {argv:?}"
    );
}
