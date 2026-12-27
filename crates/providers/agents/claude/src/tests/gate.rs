//! The green ink hook, project settings and deny lists.

use super::*;

#[test]
fn versions_are_compared_by_their_numbers() {
    assert!(older_than("2.1.294", "2.1.295"));
    assert!(older_than("2.0.999", "2.1.295"));
    assert!(older_than("1.9.9", "2.1.295"));
    assert!(!older_than("2.1.295", "2.1.295"));
    assert!(!older_than("2.1.326 (Claude Code)", "2.1.295"));
    assert!(!older_than("2.10.0", "2.9.9"));
    assert!(older_than("not a version", "2.1.295"), "unknown is refused");
}

#[test]
fn a_taken_over_run_on_a_claude_code_below_the_hooks_minimum_is_refused() {
    let (started, writes) = start_on(Some("2.1.294"), start_request("go", Some("2.1.295")));
    let Err(error) = started else {
        panic!("an old Claude Code is refused");
    };
    assert!(error.to_string().contains("2.1.295"), "{error}");
    let written = written(&writes);
    assert!(
        !written.contains("\"type\":\"user\""),
        "nothing was sent: {written}"
    );
    // Its version unknown is as bad: the hook's behaviour on failure is not known.
    let (started, _) = start_on(None, start_request("go", Some("2.1.295")));
    assert!(started.is_err());
    // A new enough one starts, and so does any version when no hook is taking over.
    assert!(
        start_on(Some("2.1.295"), start_request("go", Some("2.1.295")))
            .0
            .is_ok()
    );
    assert!(start_on(Some("1.0.0"), start_request("go", None)).0.is_ok());
}

/// The hook as the Claude Code hooks reference describes a `PreToolUse` command hook: a
/// regex matcher over tool names, exec form `command` + `args`, `timeout` in seconds.
#[test]
fn a_run_with_a_station_gets_the_green_ink_hook_in_its_settings() {
    let mut environment = cable_environment();
    environment.insert(GATE_PROGRAM_ENV.to_owned(), "/opt/ai6/bin/ai6".to_owned());
    let mut argv = vec!["claude".to_owned()];
    add_mission_settings(
        &mut argv,
        &environment,
        &RunOverlays::default(),
        &RunNetwork::default(),
    );

    assert_eq!(argv[1], "--settings");
    let settings: Value = serde_json::from_str(&argv[2]).unwrap();
    assert_eq!(settings["disableAllHooks"], false);
    let entry = &settings["hooks"]["PreToolUse"][0];
    let matcher = entry["matcher"].as_str().unwrap();
    for tool in ["Bash", "PowerShell"] {
        assert!(matcher.split('|').any(|name| name == tool), "{tool}");
    }
    let hook = &entry["hooks"][0];
    assert_eq!(hook["type"], "command");
    assert_eq!(hook["command"], "/opt/ai6/bin/ai6");
    assert_eq!(
        hook["args"],
        json!([
            "green-ink",
            "gate",
            "--cable-url",
            "http://127.0.0.1:43210/mcp"
        ]),
        "the endpoint is pinned in the hook itself"
    );
    assert_eq!(hook["onFailure"], "block");
    assert!(hook["timeout"].as_u64().unwrap() >= 30);
    assert!(
        !argv[2].contains("cable-token"),
        "the hook reads the token from its environment"
    );

    // Unnamed, the gate is the program hosting the handler.
    let mut argv = vec!["claude".to_owned()];
    add_mission_settings(
        &mut argv,
        &cable_environment(),
        &RunOverlays::default(),
        &RunNetwork::default(),
    );
    let settings: Value = serde_json::from_str(&argv[2]).unwrap();
    assert_eq!(
        settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        std::env::current_exe().unwrap().to_string_lossy().as_ref()
    );

    // Without a Station to ask there is no gate.
    let mut argv = vec!["claude".to_owned()];
    add_mission_settings(
        &mut argv,
        &BTreeMap::new(),
        &RunOverlays::default(),
        &RunNetwork::default(),
    );
    assert_eq!(argv, ["claude"]);
}

#[test]
fn start_and_resume_both_pass_the_gate() {
    let mut environment = cable_environment();
    environment.insert(
        "CLAUDE_FIXTURE_RUN_ID".to_owned(),
        "claude-gate-run".to_owned(),
    );
    let terminal = ProcessTerminal::new();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-gate-fixture".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let working_directory = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let started = handler
        .start(
            AgentStart {
                mission_id: "mission-gate".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "push when approved".to_owned(),
                initial_context: Vec::new(),
                working_directory: working_directory.clone(),
                clearance: "field".to_owned(),
                environment: environment.clone(),
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: None,
                overlays: Default::default(),
                loadout: Default::default(),
                web: Default::default(),
                ledger: None,
                cache_lifetime: Default::default(),
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    read_to_completion(&started);
    started.close().unwrap();
    let resumed = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-gate".parse().unwrap(),
                run_id: RunId::try_new("claude-gate-run").unwrap(),
                message: Some("approved".to_owned()),
                working_directory,
                environment,
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: None,
                initial_context: Vec::new(),
                overlays: Default::default(),
                loadout: Default::default(),
                web: Default::default(),
                cache_lifetime: Default::default(),
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    read_to_completion(&resumed);
    resumed.close().unwrap();
    for spec in terminal.specs.lock().unwrap().iter() {
        let position = spec
            .argv
            .iter()
            .position(|argument| argument == "--settings")
            .expect("the gate is passed");
        assert!(spec.argv[position + 1].contains("green-ink"));
    }
}

/// `--setting-sources` takes `user`, `project` and `local`; `--strict-mcp-config` keeps only
/// `--mcp-config`'s servers; `--settings` sits above the setting files and is not one of
/// them (Claude Code CLI reference and settings precedence, code.claude.com/docs).
#[test]
fn project_settings_are_shut_out_unless_allowed_and_the_gate_stays_either_way() {
    let mut environment = cable_environment();
    environment.insert(
        "CLAUDE_FIXTURE_RUN_ID".to_owned(),
        "claude-settings-run".to_owned(),
    );
    let terminal = ProcessTerminal::new();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-settings-fixture".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let working_directory = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let start = |(project_settings, project_mcp, answer_only)| AgentStart {
        mission_id: "mission-settings".parse().unwrap(),
        agent_id: "007".to_owned(),
        prompt: "work".to_owned(),
        initial_context: Vec::new(),
        working_directory: working_directory.clone(),
        clearance: "field".to_owned(),
        environment: environment.clone(),
        model: None,
        effort: None,
        max_cost_micro_usd: None,
        project_settings,
        project_mcp,
        answer_only,
        assistant: None,
        overlays: Default::default(),
        loadout: Default::default(),
        web: Default::default(),
        ledger: None,
        cache_lifetime: Default::default(),
    };
    for mode in [
        (false, false, false),
        (true, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let started = handler
            .start(start(mode), terminal.clone().into_object())
            .unwrap();
        read_to_completion(&started);
        started.close().unwrap();
    }
    let resumed = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-settings".parse().unwrap(),
                run_id: RunId::try_new("claude-settings-run").unwrap(),
                message: None,
                working_directory: working_directory.clone(),
                environment: environment.clone(),
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: None,
                initial_context: Vec::new(),
                overlays: Default::default(),
                loadout: Default::default(),
                web: Default::default(),
                cache_lifetime: Default::default(),
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    resumed.close().unwrap();

    let specs = terminal.specs.lock().unwrap();
    let shut_out = |argv: &[String]| {
        argv.windows(2)
            .any(|pair| pair[0] == "--setting-sources" && pair[1] == "user")
            && argv
                .iter()
                .any(|argument| argument == "--strict-mcp-config")
    };
    let has = |argv: &[String], flag: &str| argv.iter().any(|argument| argument == flag);
    let (ignored, loaded, pinned, answer_only, resumed) = (
        &specs[0].argv,
        &specs[1].argv,
        &specs[2].argv,
        &specs[3].argv,
        &specs[4].argv,
    );
    // Answer-only wins over everything else asked for: no tool, no server, no gate.
    assert!(shut_out(answer_only), "{answer_only:?}");
    assert!(has(answer_only, "--restricted") && has(answer_only, "--tools="));
    let position = |flag: &str| answer_only.iter().position(|a| a == flag).unwrap();
    assert_eq!(
        answer_only[position("--disallowedTools") + 1],
        ANSWER_ONLY_DENIED
    );
    assert_eq!(
        answer_only[position("--mcp-config") + 1],
        r#"{"mcpServers":{}}"#
    );
    assert!(!has(answer_only, "--settings"), "no gate: nothing to gate");
    assert!(!answer_only.iter().any(|a| a.contains("ai6-cables")));
    assert!(shut_out(ignored), "{ignored:?}");
    assert!(
        !answer_only.iter().any(|a| a.contains("dontAsk")),
        "answer-only has no mode"
    );
    assert!(has(ignored, "--settings") && has(ignored, "--mcp-config"));
    assert!(!has(loaded, "--setting-sources") && !has(loaded, "--strict-mcp-config"));
    assert!(
        has(loaded, "--settings"),
        "the gate does not depend on the mode"
    );
    assert!(
        !has(pinned, "--setting-sources") && has(pinned, "--strict-mcp-config"),
        "settings without .mcp.json keep only AI6's servers: {pinned:?}"
    );
    assert!(shut_out(resumed), "{resumed:?}");
    let advisor = |index: usize| {
        specs[index]
            .env
            .as_ref()
            .unwrap()
            .get(DISABLE_ADVISOR_ENV)
            .cloned()
    };
    assert_eq!(
        advisor(3).as_deref(),
        Some("1"),
        "answer-only has no advisor"
    );
    assert_eq!(advisor(0), None, "an Operation's Run keeps its own");
    let instructions = |index: usize| {
        specs[index]
            .env
            .as_ref()
            .unwrap()
            .get("CLAUDE_CODE_DISABLE_CLAUDE_MDS")
            .cloned()
    };
    assert_eq!(
        instructions(3).as_deref(),
        Some("1"),
        "answer-only loads no CLAUDE.md, the user's own included"
    );
    assert_eq!(instructions(0), None, "an Operation's Run keeps its own");
}

/// Claude Code 2.1.310 warns that a deny rule naming `MultiEdit` or `LS` matches no known
/// tool.
#[test]
fn deny_lists_name_only_tools_claude_code_knows() {
    let lists = [
        OWN_TOOLS.join(","),
        ANSWER_ONLY_DENIED.to_owned(),
        ASSISTANT_DENIED.to_owned(),
        FIELD_DENIED.join(","),
    ];
    for list in lists {
        for gone in ["MultiEdit", "LS"] {
            assert!(
                !list.split(',').any(|name| name == gone),
                "{gone} in {list}"
            );
        }
    }
}
