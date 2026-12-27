//! An assistant's thread: its servers, scripts and sandbox.

use super::*;

/// `mcp_servers.<name>.url` and `bearer_token_env_var` are Codex's streamable HTTP server
/// keys, and `sandbox`, `approvalPolicy` and `config` are `thread/start` and
/// `thread/resume` parameters, as the app-server schema this handler already speaks has
/// them.
#[test]
fn an_assistant_thread_has_only_its_mcp_servers_read_only_on_start_and_resume() {
    let terminal = ProcessTerminal::new();
    let run_id = RunId::try_new("codex-assistant-thread").unwrap();
    let environment = BTreeMap::from([
        ("CODEX_FIXTURE_THREAD_ID".to_owned(), run_id.to_string()),
        ("CODEX_FIXTURE_SHOW_POLICY".to_owned(), "1".to_owned()),
        (
            "AI6_MONEYPENNY_MCP_URL".to_owned(),
            "https://exports.example/v1/moneypenny/mcp".to_owned(),
        ),
        (
            "AI6_MONEYPENNY_MCP_TOKEN".to_owned(),
            "conversation-token".to_owned(),
        ),
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:1/mcp".to_owned(),
        ),
        ("AI6_CABLE_MCP_TOKEN".to_owned(), "cable-token".to_owned()),
        (
            "CODEX_FIXTURE_MCP_LIST".to_owned(),
            MCP_LIST_ASSISTANT.replace('\n', ""),
        ),
    ]);
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-assistant-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let cwd = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let started = handler
        .start(
            AgentStart {
                mission_id: "assistant-conversation".parse().unwrap(),
                agent_id: "moneypenny".to_owned(),
                prompt: "Which Stations are busy?".to_owned(),
                initial_context: vec!["You are Moneypenny.".to_owned()],
                working_directory: cwd.clone(),
                clearance: "desk".to_owned(),
                environment: environment.clone(),
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: true,
                project_mcp: true,
                answer_only: false,
                assistant: Some(AssistantMode::moneypenny()),
                overlays: Default::default(),
                loadout: Default::default(),
                web: Default::default(),
                ledger: None,
                cache_lifetime: Default::default(),
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    let started_events = read_to_completion(&started);
    started.close().unwrap();
    let resumed = handler
        .resume(
            AgentResume {
                clearance: "desk".to_owned(),
                mission_id: "assistant-conversation".parse().unwrap(),
                run_id,
                message: Some("And now?".to_owned()),
                working_directory: cwd.clone(),
                environment,
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: true,
                project_mcp: true,
                answer_only: false,
                assistant: Some(AssistantMode::moneypenny()),
                initial_context: Vec::new(),
                overlays: Default::default(),
                loadout: Default::default(),
                web: Default::default(),
                cache_lifetime: Default::default(),
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    let resumed_events = read_to_completion(&resumed);
    resumed.close().unwrap();
    for events in [started_events, resumed_events] {
        let policy = events
            .iter()
            .find_map(|event| event.text.as_deref()?.strip_prefix("policy: "))
            .expect("the thread's policy was reported");
        let policy: Value = serde_json::from_str(policy).unwrap();
        assert_eq!(policy["sandbox"], "read-only");
        assert_eq!(policy["approvalPolicy"], "never");
        assert_eq!(policy["config"]["web_search"], "disabled");
    }
    let all_specs = terminal.specs.lock().unwrap();
    let specs = all_specs
        .iter()
        .filter(|spec| spec.argv[1] == "app-server")
        .collect::<Vec<_>>();
    assert_eq!(specs.len(), 2);
    let settings = [
        vec![
            "-c".to_owned(),
            "mcp_servers={moneypenny={url=\"https://exports.example/v1/moneypenny/mcp\",\
                 bearer_token_env_var=\"AI6_MONEYPENNY_MCP_TOKEN\",\
                 default_tools_approval_mode=\"approve\"}}"
                .to_owned(),
        ],
        no_built_in_tools(false),
        vec!["-c".to_owned(), "project_doc_max_bytes=0".to_owned()],
        untrusted_project(&cwd).to_vec(),
    ]
    .concat();
    // The fixture's feature list enables code_mode_host, secret_auth_storage and
    // tool_suggest; the kept one stays on. Codex lists the user's node_repl beside the
    // thread's own server.
    let features_off = [
        "-c",
        "features.code_mode_host=false",
        "-c",
        "features.tool_suggest=false",
    ]
    .map(str::to_owned);
    let switched_off = [
        features_off.to_vec(),
        vec![
            "-c".to_owned(),
            "mcp_servers.node_repl.enabled=false".to_owned(),
        ],
    ]
    .concat();
    let listed = all_specs
        .iter()
        .find(|spec| spec.argv[1] == "mcp")
        .expect("the MCP servers were listed");
    assert_eq!(
        listed.argv[1..],
        [
            vec!["mcp".to_owned(), "list".to_owned(), "--json".to_owned()],
            settings.clone(),
            features_off.to_vec()
        ]
        .concat(),
        "with the thread's settings and features"
    );
    let expected = [
        vec![
            "codex-assistant-fixture".to_owned(),
            "app-server".to_owned(),
        ],
        settings.clone(),
        switched_off.to_vec(),
    ]
    .concat();
    let checked = all_specs
        .iter()
        .find(|spec| spec.argv.len() > 2 && spec.argv[1..3] == ["debug", "prompt-input"])
        .expect("the tools were checked");
    assert_eq!(
        checked.argv[3..],
        [settings, switched_off.to_vec()].concat(),
        "with the app server's own settings"
    );
    assert_eq!(checked.env, specs[0].env, "and environment");
    assert_eq!(checked.cwd, specs[0].cwd, "and working directory");
    assert_no_built_in_tools(&specs[0].argv);
    assert_no_built_in_tools(&specs[1].argv);
    assert_eq!(
        specs[0].argv, expected,
        "only Moneypenny's server, no Cables"
    );
    assert_eq!(specs[1].argv, expected, "and so on resume");
    let (key, value) = expected[3].split_once('=').unwrap();
    let parsed: toml::Table = toml::from_str(&format!("{key} = {value}")).unwrap();
    let servers = parsed["mcp_servers"].as_table().unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(
        servers["moneypenny"]["bearer_token_env_var"].as_str(),
        Some("AI6_MONEYPENNY_MCP_TOKEN")
    );
    assert!(all_specs.iter().all(|spec| {
        spec.argv
            .iter()
            .all(|argument| !argument.contains("conversation-token"))
    }));
}

#[test]
fn an_assistant_with_scripts_runs_them_in_the_sandbox_profile_as_a_weakening() {
    let context =
        std::env::temp_dir().join(format!("ai6-codex-context-{}.md", std::process::id()));
    std::fs::write(&context, "CONTEXT-FILE-MARKER: her memory\n").unwrap();
    let mut mode = AssistantMode::moneypenny();
    mode.network.policy = ai6::NetworkPolicy::Limited;
    mode.interpreters.push("python3".to_owned());
    mode.files = vec!["personal".to_owned(), "scratch".to_owned()];
    mode.context_file = Some(context.to_string_lossy().into_owned());
    mode.network.allowed_hosts.push("example.com".to_owned());
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-scripts-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let terminal = ProcessTerminal::new();
    let start = assistant_start(mode.clone(), "Chart it.");
    let run = handler
        .start(start.clone(), terminal.clone().into_object())
        .unwrap();
    let events = read_to_completion(&run);
    run.close().unwrap();
    let _ = std::fs::remove_file(&context);
    assert_eq!(events[0].kind, "weakened", "{events:?}");
    let weakening = events[0].text.clone().unwrap();
    assert!(
        weakening.contains("functions.exec and functions.wait")
            && weakening.contains("inside Codex's sandbox, not only python3"),
        "{weakening}"
    );
    let policy = reported_policy(&events);
    assert_eq!(
        policy["sandbox"],
        Value::Null,
        "the profile decides: {policy}"
    );
    assert_eq!(policy["approvalPolicy"], "never");
    let instructions = policy["developerInstructions"].as_str().unwrap();
    assert!(
        instructions.starts_with("You are Moneypenny.")
            && instructions.contains("CONTEXT-FILE-MARKER: her memory")
            && instructions.contains("no network access"),
        "{instructions}"
    );

    let specs = terminal.specs.lock().unwrap();
    let server = specs
        .iter()
        .find(|spec| spec.argv[1] == "app-server")
        .unwrap();
    let has = |setting: &str| server.argv.iter().any(|argument| argument == setting);
    let starts = |prefix: &str| {
        server
            .argv
            .iter()
            .any(|argument| argument.starts_with(prefix))
    };
    assert!(
        starts("permissions.ai6_assistant={filesystem={")
            && has("default_permissions=\"ai6_assistant\"")
            && starts("shell_environment_policy.include_only=[")
            && has("project_doc_max_bytes=0"),
        "{:?}",
        server.argv
    );
    assert_eq!(has("windows.sandbox=\"mxc\""), cfg!(windows));
    assert!(
        !has("features.shell_tool=false") && !has("features.code_mode_host=false"),
        "exec and its command tools stay on: {:?}",
        server.argv
    );
    assert!(has("features.tool_suggest=false"), "other features go");
    let checked = specs
        .iter()
        .find(|spec| spec.argv.len() > 2 && spec.argv[1..3] == ["debug", "prompt-input"])
        .unwrap();
    assert!(
        !checked
            .argv
            .iter()
            .any(|a| a == "features.shell_tool=false")
    );
    drop(specs);

    let resumed = handler
        .resume(
            AgentResume {
                clearance: "desk".to_owned(),
                mission_id: start.mission_id.clone(),
                run_id: RunId::try_new("codex-scripts-thread").unwrap(),
                message: Some("Again.".to_owned()),
                working_directory: start.working_directory.clone(),
                environment: start.environment.clone(),
                model: start.model.clone(),
                effort: None,
                max_cost_micro_usd: None,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: Some(mode),
                initial_context: Vec::new(),
                overlays: Default::default(),
                loadout: Default::default(),
                web: Default::default(),
                cache_lifetime: Default::default(),
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    let events = read_to_completion(&resumed);
    resumed.close().unwrap();
    let policy = reported_policy(&events);
    assert_eq!(policy["sandbox"], Value::Null);
    assert_eq!(policy["approvalPolicy"], "never");
}

#[test]
fn a_users_codex_configuration_that_widens_the_scripts_sandbox_refuses_the_thread() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-widened-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let mut mode = AssistantMode::moneypenny();
    mode.interpreters.push("python3".to_owned());
    mode.files = vec!["personal".to_owned()];
    for user in [
        json!({"permissions": {"ai6_assistant": {"network": {"enabled": true}}}}),
        json!({"shell_environment_policy": {"set": {"TMPDIR": "/elsewhere"}}}),
    ] {
        let mut start = assistant_start(mode.clone(), "Chart it.");
        start
            .environment
            .insert("CODEX_FIXTURE_USER_CONFIG".to_owned(), user.to_string());
        let terminal = ProcessTerminal::new();
        let refused = handler
            .start(start.clone(), terminal.clone().into_object())
            .err()
            .unwrap_or_else(|| panic!("started with {user}"));
        assert!(
            refused.to_string().contains("changes the sandbox"),
            "{refused}"
        );
        let refused = handler
            .resume(
                AgentResume {
                    clearance: "desk".to_owned(),
                    mission_id: start.mission_id.clone(),
                    run_id: RunId::try_new("codex-scripts-thread").unwrap(),
                    message: None,
                    working_directory: start.working_directory.clone(),
                    environment: start.environment.clone(),
                    model: start.model.clone(),
                    effort: None,
                    max_cost_micro_usd: None,
                    project_settings: false,
                    project_mcp: false,
                    answer_only: false,
                    assistant: Some(mode.clone()),
                    initial_context: Vec::new(),
                    overlays: Default::default(),
                    loadout: Default::default(),
                    web: Default::default(),
                    cache_lifetime: Default::default(),
                },
                terminal.into_object(),
            )
            .err()
            .unwrap_or_else(|| panic!("resumed with {user}"));
        assert!(
            refused.to_string().contains("changes the sandbox"),
            "{refused}"
        );
    }
}

#[test]
fn scripted_commands_run_and_are_reported_as_a_tool() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-commands-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    for unsandboxed in [false, true] {
        let mut mode = AssistantMode::moneypenny();
        mode.interpreters.push("python3".to_owned());
        mode.files = vec!["personal".to_owned()];
        mode.unsandboxed = unsandboxed;
        let terminal = ProcessTerminal::new();
        let run = handler
            .start(
                assistant_start(mode, "item: commandExecution"),
                terminal.clone().into_object(),
            )
            .unwrap();
        let events = until_end(&run);
        run.close().unwrap();
        assert_eq!(events.last().unwrap().kind, "completed", "{events:?}");
        let reported = events
            .iter()
            .any(|event| event.tools.iter().any(|tool| tool == "exec_command"));
        assert!(reported, "a script may read her files: {events:?}");
        let policy = reported_policy(&events);
        let specs = terminal.specs.lock().unwrap();
        let server = specs
            .iter()
            .find(|spec| spec.argv[1] == "app-server")
            .unwrap();
        let profiled = server
            .argv
            .iter()
            .any(|argument| argument.starts_with("permissions."));
        if unsandboxed {
            assert_eq!(policy["sandbox"], "danger-full-access");
            assert!(!profiled);
        } else {
            assert_eq!(policy["sandbox"], Value::Null);
            assert!(profiled);
        }
    }
}

const MCP_LIST_ASSISTANT: &str =
    include_str!("../../tests/fixtures/codex-0.164.0/mcp-list-assistant.json");

#[test]
fn an_assistant_mode_the_codex_handler_cannot_confine_is_refused() {
    let environment = BTreeMap::from([
        (
            "AI6_MONEYPENNY_MCP_URL".to_owned(),
            "https://exports.example/v1/moneypenny/mcp".to_owned(),
        ),
        ("AI6_MONEYPENNY_MCP_TOKEN".to_owned(), "token".to_owned()),
    ]);
    let mut skills = AssistantMode::moneypenny();
    skills.skills.push("pdf".to_owned());
    skills.skills_dir = Some(
        std::env::temp_dir()
            .join(".claude")
            .to_string_lossy()
            .into_owned(),
    );
    let refused = assistant_argv("codex", &environment, &skills, None).unwrap_err();
    assert_eq!(refused.status, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(
        refused.to_string().contains("no list of allowed skills"),
        "{refused}"
    );
    assert!(
        assistant_argv(
            "codex",
            &BTreeMap::new(),
            &AssistantMode::moneypenny(),
            None
        )
        .is_err(),
        "no endpoint in the environment"
    );
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    assert!(
        handler.assistant_skills().unwrap().is_some(),
        "a Station installs no skill for it"
    );
}

#[test]
fn her_default_network_is_denied_and_the_handler_keeps_to_it() {
    assert_eq!(
        AssistantMode::moneypenny().network.policy,
        ai6::NetworkPolicy::Denied
    );
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    assert_eq!(handler.assistant_network().unwrap(), None);
}

#[test]
fn without_interpreters_files_and_a_network_add_no_tool_and_she_is_told() {
    let environment = BTreeMap::from([
        (
            "AI6_MONEYPENNY_MCP_URL".to_owned(),
            "https://exports.example/v1/moneypenny/mcp".to_owned(),
        ),
        ("AI6_MONEYPENNY_MCP_TOKEN".to_owned(), "token".to_owned()),
    ]);
    let mut mode = AssistantMode::moneypenny();
    mode.files.push("personal".to_owned());
    mode.network.policy = ai6::NetworkPolicy::Open;
    let argv = assistant_argv("codex", &environment, &mode, None).unwrap();
    assert_no_built_in_tools(&argv);
    assert!(
        !argv
            .iter()
            .any(|argument| argument.starts_with("permissions.")),
        "no sandbox profile without scripts: {argv:?}"
    );
    assert_eq!(
        restriction(false, Some(&mode), None, false),
        Some(Restriction {
            servers: vec!["moneypenny".to_owned()],
            commands: false,
            file_changes: false,
            asks_file_changes: false,
        })
    );
    let told = assistant_instructions(
        &mode,
        Scripts::None,
        CodexConfig::default().context_file_bytes,
    )
    .unwrap();
    assert!(
        told.iter().any(|line| line.contains("no file tools")),
        "{told:?}"
    );
    let mut params = ThreadPolicy::default();
    set_approval_policy(&mut params, &environment, true, Scripts::None, false);
    assert_eq!(params.sandbox, Some("read-only"));
}

#[test]
fn an_assistant_with_cable_grants_gets_both_servers() {
    let environment = BTreeMap::from([
        (
            "AI6_MONEYPENNY_MCP_URL".to_owned(),
            "https://exports.example/v1/moneypenny/mcp".to_owned(),
        ),
        ("AI6_MONEYPENNY_MCP_TOKEN".to_owned(), "token".to_owned()),
        (
            "AI6_ASSISTANT_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:4100/mcp".to_owned(),
        ),
        (
            "AI6_ASSISTANT_CABLE_MCP_TOKEN".to_owned(),
            "cable-token".to_owned(),
        ),
    ]);
    let argv = assistant_argv(
        "codex",
        &environment,
        &AssistantMode::moneypenny().cables(),
        None,
    )
    .unwrap();
    let (key, value) = argv[3].split_once('=').unwrap();
    let parsed: toml::Table = toml::from_str(&format!("{key} = {value}")).unwrap();
    assert_eq!(
        parsed["mcp_servers"],
        toml::Value::Table(
            toml::from_str(
                "moneypenny = { url = \"https://exports.example/v1/moneypenny/mcp\", \
                     bearer_token_env_var = \"AI6_MONEYPENNY_MCP_TOKEN\", \
                     default_tools_approval_mode = \"approve\" }\n\
                     cables = { url = \"http://127.0.0.1:4100/mcp\", \
                     bearer_token_env_var = \"AI6_ASSISTANT_CABLE_MCP_TOKEN\", \
                     default_tools_approval_mode = \"approve\" }"
            )
            .unwrap()
        )
    );
    assert!(!argv.iter().any(|a| a.contains("cable-token")));
}

#[test]
fn cable_mcp_config_passes_url_and_token_name_without_token_value() {
    let environment = std::collections::BTreeMap::from([
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:43210/mcp".to_owned(),
        ),
        (
            "AI6_CABLE_MCP_TOKEN".to_owned(),
            "run-secret-token".to_owned(),
        ),
    ]);

    let argv = app_server_argv("codex", &environment, &RunNetwork::default());
    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.ai6-cables.url=\"http://127.0.0.1:43210/mcp\""
    }));
    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.ai6-cables.bearer_token_env_var=\"AI6_CABLE_MCP_TOKEN\""
    }));
    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.ai6-cables.default_tools_approval_mode=\"approve\""
    }));
    assert!(
        argv.iter()
            .all(|argument| !argument.contains("run-secret-token"))
    );
}
