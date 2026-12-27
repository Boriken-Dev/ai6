//! The tools a Run has at each clearance and placement.

use super::*;

#[test]
fn cable_mcp_config_uses_environment_placeholders_for_auth() {
    let environment = BTreeMap::from([
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:43210/mcp".to_owned(),
        ),
        (
            "AI6_CABLE_MCP_TOKEN".to_owned(),
            "run-secret-token".to_owned(),
        ),
    ]);
    let mut argv = vec!["claude".to_owned()];

    add_mcp(&mut argv, &environment);

    let position = |flag: &str| argv.iter().position(|argument| argument == flag).unwrap();
    let config = &argv[position("--mcp-config") + 1];
    assert!(config.contains("${AI6_CABLE_MCP_URL}"));
    assert!(config.contains("${AI6_CABLE_MCP_TOKEN}"));
    assert!(!config.contains("run-secret-token"));
}

#[test]
fn the_theater_tools_get_the_clients_timeout_the_station_names() {
    let mut environment = BTreeMap::from([
        ("AI6_THEATER_MCP_URL".to_owned(), "http://b/mcp".to_owned()),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "b".to_owned()),
        (
            "AI6_THEATER_MCP_TIMEOUT_MS".to_owned(),
            "3630000".to_owned(),
        ),
    ]);
    let harness = harness_environment(&environment, false, None);
    assert_eq!(harness["MCP_TOOL_TIMEOUT"], "3630000");
    environment.insert("MCP_TOOL_TIMEOUT".to_owned(), "5000".to_owned());
    assert_eq!(
        harness_environment(&environment, false, None)["MCP_TOOL_TIMEOUT"],
        "5000",
        "the Agent's own setting stands"
    );
}

#[test]
fn no_theater_tools_leave_the_clients_timeout_alone() {
    let cables = BTreeMap::from([
        ("AI6_CABLE_MCP_URL".to_owned(), "http://a/mcp".to_owned()),
        ("AI6_CABLE_MCP_TOKEN".to_owned(), "a".to_owned()),
    ]);
    assert!(!harness_environment(&cables, false, None).contains_key("MCP_TOOL_TIMEOUT"));
    let stray = BTreeMap::from([("AI6_THEATER_MCP_TIMEOUT_MS".to_owned(), "1".to_owned())]);
    assert!(!harness_environment(&stray, false, None).contains_key("MCP_TOOL_TIMEOUT"));
}

#[test]
fn a_run_with_both_servers_allows_exactly_their_tools() {
    let environment = BTreeMap::from([
        ("AI6_CABLE_MCP_URL".to_owned(), "http://a/mcp".to_owned()),
        ("AI6_CABLE_MCP_TOKEN".to_owned(), "a".to_owned()),
        ("AI6_THEATER_MCP_URL".to_owned(), "http://b/mcp".to_owned()),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "b".to_owned()),
    ]);
    let mut argv = vec!["claude".to_owned()];
    add_field_tools(
        &mut argv,
        &environment,
        &ClaudeSettings::default(),
        true,
        &RunNetwork::default(),
    );
    let allowed = argv
        .iter()
        .position(|argument| argument == "--allowedTools")
        .unwrap();
    // Under dontAsk a tool no rule allows is denied, and an MCP tool is no exception. No
    // other server is named, so another server's tools stay denied.
    let rules: Vec<&str> = argv[allowed + 1].split(',').collect();
    assert_eq!(&rules[..2], ["mcp__ai6-cables", "mcp__ai6-theater"]);
    assert_eq!(
        rules
            .iter()
            .filter(|rule| rule.starts_with("mcp__"))
            .count(),
        2
    );
    assert_eq!(
        argv.iter()
            .filter(|argument| *argument == "--allowedTools")
            .count(),
        1
    );
}

#[test]
fn a_run_without_ai6_servers_allows_no_server() {
    let mut argv = vec!["claude".to_owned()];
    add_mcp(&mut argv, &BTreeMap::new());
    assert_eq!(argv, ["claude"]);
    add_field_tools(
        &mut argv,
        &BTreeMap::new(),
        &ClaudeSettings::default(),
        true,
        &RunNetwork::default(),
    );
    assert!(!argv.iter().any(|argument| argument.contains("mcp__")));
}

#[test]
fn remote_hands_turns_off_claudes_own_tools_and_adds_the_theater_server() {
    let environment = BTreeMap::from([
        (
            "AI6_THEATER_MCP_URL".to_owned(),
            "http://127.0.0.1:43211/mcp".to_owned(),
        ),
        (
            "AI6_THEATER_MCP_TOKEN".to_owned(),
            "theater-secret-token".to_owned(),
        ),
    ]);
    let mut argv = vec!["claude".to_owned()];
    let settings = ClaudeSettings {
        allowed_tools: vec!["Bash".to_owned(), "Edit(/src/**)".to_owned()],
        denied_tools: Vec::new(),
    };

    add_field_tools(
        &mut argv,
        &environment,
        &settings,
        true,
        &RunNetwork::default(),
    );
    add_mcp(&mut argv, &environment);

    let position = |flag: &str| argv.iter().position(|argument| argument == flag).unwrap();
    let disallowed = &argv[position("--disallowedTools") + 1];
    for tool in ["Bash", "Edit", "Write", "Read", "Grep"] {
        assert!(disallowed.split(',').any(|name| name == tool), "{tool}");
    }
    let offered = &argv[position("--tools") + 1];
    for tool in OWN_TOOLS {
        assert!(!offered.split(',').any(|name| name == tool), "{offered}");
    }
    // A setting's rule goes on the list, and the deny rule beats it.
    let allowed = &argv[position("--allowedTools") + 1];
    assert_eq!(
        allowed,
        "mcp__ai6-theater,TodoWrite,TaskCreate,TaskGet,TaskList,TaskUpdate,Bash,Edit(/src/**)"
    );
    let config = &argv[position("--mcp-config") + 1];
    assert!(config.contains("ai6-theater") && !config.contains("ai6-cables"));
    assert!(config.contains("${AI6_THEATER_MCP_TOKEN}"));
    assert!(
        !argv
            .iter()
            .any(|argument| argument.contains("theater-secret-token"))
    );
    // A variadic flag is closed by the next flag, so no value runs on into another.
    assert!(position("--tools") < position("--permission-mode"));
    assert!(position("--disallowedTools") < position("--allowedTools"));
    assert!(position("--allowedTools") < position("--mcp-config"));
}

#[test]
fn a_taken_over_run_keeps_its_shell_for_the_hook_and_loads_the_stations_plugin() {
    let environment = BTreeMap::from([
        ("AI6_THEATER_MCP_URL".to_owned(), "http://b/mcp".to_owned()),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "b".to_owned()),
        (
            "AI6_THEATER_PLUGIN_DIR".to_owned(),
            "/run/ai6/plugin".to_owned(),
        ),
    ]);
    let mut argv = Vec::new();
    add_field_tools(
        &mut argv,
        &environment,
        &ClaudeSettings::default(),
        true,
        &RunNetwork::default(),
    );
    add_mcp(&mut argv, &environment);
    let (offered, denied, allowed) = field_flags(&argv);
    let names = |list: &str| list.split(',').map(str::to_owned).collect::<Vec<_>>();
    for shell in ["Bash", "PowerShell"] {
        assert!(names(&offered).contains(&shell.to_owned()), "{offered}");
        assert!(!names(&denied).contains(&shell.to_owned()), "{denied}");
    }
    for file in ["Edit", "Write", "NotebookEdit", "Read", "Glob", "Grep"] {
        assert!(!names(&offered).contains(&file.to_owned()), "{offered}");
        assert!(names(&denied).contains(&file.to_owned()), "{denied}");
    }
    assert!(names(&allowed).contains(&"Bash".to_owned()), "{allowed}");
    assert!(
        argv.iter()
            .any(|argument| argument == "--plugin-dir=/run/ai6/plugin"),
        "{argv:?}"
    );
    // Without the plugin, the shell stays off: nothing would turn it to the Theater.
    let mut argv = Vec::new();
    let mut plain = environment.clone();
    plain.remove("AI6_THEATER_PLUGIN_DIR");
    add_field_tools(
        &mut argv,
        &plain,
        &ClaudeSettings::default(),
        true,
        &RunNetwork::default(),
    );
    add_mcp(&mut argv, &plain);
    let (offered, denied, _) = field_flags(&argv);
    assert!(!names(&offered).contains(&"Bash".to_owned()), "{offered}");
    assert!(names(&denied).contains(&"Bash".to_owned()), "{denied}");
    assert!(
        !argv
            .iter()
            .any(|argument| argument.starts_with("--plugin-dir"))
    );
}

#[test]
fn a_field_run_runs_by_the_explicit_list_on_start_and_resume() {
    let mut environment = cable_environment();
    environment.insert(
        "CLAUDE_FIXTURE_RUN_ID".to_owned(),
        "claude-field-run".to_owned(),
    );
    let terminal = ProcessTerminal::new();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-field-fixture".to_owned(),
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
                mission_id: "mission-field".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "work".to_owned(),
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
                mission_id: "mission-field".parse().unwrap(),
                run_id: RunId::try_new("claude-field-run").unwrap(),
                message: None,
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
    resumed.close().unwrap();
    let specs = terminal.specs.lock().unwrap();
    for spec in specs.iter() {
        let (offered, denied, allowed) = field_flags(&spec.argv);
        assert_eq!(offered, format!("{DEFAULT_OFFERED},ToolSearch"));
        assert_eq!(denied, "WebFetch,WebSearch,Agent");
        assert_eq!(allowed, format!("mcp__ai6-cables,{DEFAULT_ALLOWED}"));
        // A gated Run keeps the same list: the gate decides each command.
        let settings = settings_of(&spec.argv).expect("the gate");
        let hook = &settings["hooks"]["PreToolUse"][0];
        assert_eq!(hook["matcher"], "Bash|PowerShell");
    }
    assert_eq!(specs.len(), 2);
}

#[test]
fn a_field_run_without_a_station_keeps_the_list_and_has_no_gate() {
    let mut argv = Vec::new();
    add_settings(
        &mut argv,
        &BTreeMap::new(),
        "wd",
        Mode {
            project_settings: false,
            project_mcp: false,
            answer_only: false,
            commands: true,
            reads_only: false,
            web: &RunNetwork::default(),
        },
        &ClaudeSettings::default(),
        None,
        &RunOverlays::default(),
    )
    .unwrap();
    let (offered, _, allowed) = field_flags(&argv);
    assert_eq!(offered, DEFAULT_OFFERED);
    assert_eq!(allowed, DEFAULT_ALLOWED);
    assert!(!argv.iter().any(|argument| argument == "--settings"));
}

/// `ToolSearch` in `--tools` is what makes Claude Code defer the Cable tools: a Run that holds
/// them is offered it last; one without a Cable endpoint, one that works through a Theater's
/// tools, and one whose Agent denies it are not.
#[test]
fn a_run_with_cable_tools_is_offered_the_search_tool_that_defers_them() {
    let offered = |environment: &BTreeMap<String, String>, settings: &ClaudeSettings| {
        let mut argv = Vec::new();
        add_field_tools(
            &mut argv,
            environment,
            settings,
            true,
            &RunNetwork::default(),
        );
        field_flags(&argv).0
    };
    let none = ClaudeSettings::default();
    assert_eq!(
        offered(&cable_environment(), &none),
        format!("{DEFAULT_OFFERED},ToolSearch")
    );
    assert_eq!(offered(&BTreeMap::new(), &none), DEFAULT_OFFERED);
    let mut remote_hands = cable_environment();
    remote_hands.extend([
        ("AI6_THEATER_MCP_URL".to_owned(), "http://b/mcp".to_owned()),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "b".to_owned()),
    ]);
    assert!(
        !offered(&remote_hands, &none).contains("ToolSearch"),
        "the Theater's tools stay loaded"
    );
    let denied = ClaudeSettings {
        denied_tools: vec!["ToolSearch".to_owned()],
        ..ClaudeSettings::default()
    };
    assert!(!offered(&cable_environment(), &denied).contains("ToolSearch"));
    // An Agent that names it already gets it once.
    let named = ClaudeSettings {
        allowed_tools: vec!["ToolSearch".to_owned()],
        ..ClaudeSettings::default()
    };
    assert_eq!(
        offered(&cable_environment(), &named),
        format!("{DEFAULT_OFFERED},ToolSearch")
    );
    // A Run held to reading has one Cable tool and is not deferred.
    let mut argv = Vec::new();
    add_read_only_tools(&mut argv, &cable_environment());
    assert_eq!(flag(&argv, "--tools").as_deref(), Some("Read,Glob,Grep"));
}

#[test]
fn an_agents_settings_change_the_list_and_a_tool_they_add_is_offered() {
    let handler = ClaudeHandler::try_from(config(
        "allowed_tools = [\"WebFetch(domain:example.com)\", \"Skill\", \"mcp__docs\"]
denied_tools = [\"Bash(rm *)\"]
",
    ))
    .unwrap();
    let mut argv = Vec::new();
    add_field_tools(
        &mut argv,
        &BTreeMap::new(),
        &handler.settings,
        true,
        &RunNetwork::default(),
    );
    let (offered, denied, allowed) = field_flags(&argv);
    assert_eq!(offered, format!("{DEFAULT_OFFERED},WebFetch,Skill"));
    assert_eq!(
        denied, "WebSearch,Agent,Bash(rm *)",
        "the rule lifts its denial"
    );
    assert_eq!(
        allowed,
        format!("{DEFAULT_ALLOWED},WebFetch(domain:example.com),Skill,mcp__docs")
    );
    assert_eq!(
        lines(&handler.weakenings().unwrap()),
        [
            "allowed_tools = WebFetch(domain:example.com) (default: []): adds it to what its field Runs may call",
            "allowed_tools = Skill (default: []): adds it to what its field Runs may call",
            "allowed_tools = mcp__docs (default: []): adds it to what its field Runs may call",
        ]
    );
}

#[test]
fn only_a_rule_beyond_the_default_list_weakens_a_run() {
    let weakenings = |text: &str| {
        lines(
            &ClaudeHandler::try_from(config(text))
                .unwrap()
                .weakenings()
                .unwrap(),
        )
    };
    assert!(weakenings("").is_empty());
    assert!(weakenings("denied_tools = [\"Bash\", \"Read\"]").is_empty());
    assert_eq!(
        weakenings("allowed_tools = [\"Read\", \"Edit(/**)\"]"),
        [
            "allowed_tools = Read (default: []): adds it to what its desk Runs may call: it lifts the working-directory rooting of their reads"
        ],
        "a bare Read undoes the rooting a desk Run's reads have"
    );
    assert!(
        weakenings("allowed_tools = [\"WebFetch\"]\ndenied_tools = [\"WebFetch\"]").is_empty(),
        "a deny rule beats the allow rule"
    );
    assert_eq!(
        weakenings("allowed_tools = [\"Write\"]").len(),
        1,
        "a bare Write reaches outside the working directory"
    );
}

const DESK_OFFERED: &str = "Read,Glob,Grep,Edit,Write,NotebookEdit,\
                                TodoWrite,TaskCreate,TaskGet,TaskList,TaskUpdate";

const DESK_ALLOWED: &str = "Read(/**),Edit(/**),\
                                TodoWrite,TaskCreate,TaskGet,TaskList,TaskUpdate";

/// The tool flags of a start, then a resume, at `clearance` under `text`.
fn flags_at(clearance: &str, text: &str) -> Vec<(String, String, String)> {
    let mut environment = cable_environment();
    environment.insert(
        "CLAUDE_FIXTURE_RUN_ID".to_owned(),
        "claude-clearance-run".to_owned(),
    );
    let terminal = ProcessTerminal::new();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-field-fixture".to_owned(),
        ..config(text)
    })
    .unwrap();
    let working_directory = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let started = handler
        .start(
            AgentStart {
                mission_id: "mission-clearance".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "work".to_owned(),
                initial_context: Vec::new(),
                working_directory: working_directory.clone(),
                clearance: clearance.to_owned(),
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
                mission_id: "mission-clearance".parse().unwrap(),
                run_id: RunId::try_new("claude-clearance-run").unwrap(),
                message: None,
                working_directory,
                clearance: clearance.to_owned(),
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
    resumed.close().unwrap();
    let specs = terminal.specs.lock().unwrap();
    assert_eq!(specs.len(), 2);
    specs.iter().map(|spec| field_flags(&spec.argv)).collect()
}

#[test]
fn a_runs_tools_follow_its_clearance_on_start_and_resume() {
    let field = (
        format!("{DEFAULT_OFFERED},ToolSearch"),
        "WebFetch,WebSearch,Agent".to_owned(),
        format!("mcp__ai6-cables,{DEFAULT_ALLOWED}"),
    );
    let desk = (
        format!("{DESK_OFFERED},ToolSearch"),
        "WebFetch,WebSearch,Agent,Bash,PowerShell".to_owned(),
        format!("mcp__ai6-cables,{DESK_ALLOWED}"),
    );
    for clearance in ["field", "00"] {
        assert_eq!(flags_at(clearance, ""), [field.clone(), field.clone()]);
    }
    // A value the handler does not know, an empty one included, gets the least it can give.
    for clearance in ["desk", "developer", ""] {
        assert_eq!(
            flags_at(clearance, ""),
            [desk.clone(), desk.clone()],
            "{clearance:?}"
        );
    }
}

#[test]
fn a_desk_run_is_given_a_command_tool_only_by_a_rule_reported_as_a_weakening() {
    let settings = "allowed_tools = [\"Bash(git status)\"]\n";
    let flags = flags_at("desk", settings);
    assert_eq!(
        flags[0],
        (
            format!("{DESK_OFFERED},Bash,ToolSearch"),
            "WebFetch,WebSearch,Agent,PowerShell".to_owned(),
            format!("mcp__ai6-cables,{DESK_ALLOWED},Bash(git status)"),
        ),
        "the tool it names, and no other"
    );
    assert_eq!(flags[1], flags[0]);
    let weakenings = |text: &str| {
        lines(
            &ClaudeHandler::try_from(config(text))
                .unwrap()
                .weakenings()
                .unwrap(),
        )
    };
    assert_eq!(
        weakenings(settings),
        [
            "allowed_tools = Bash(git status) (default: []): adds it to what its desk Runs may call"
        ]
    );
    assert_eq!(
        weakenings("allowed_tools = [\"PowerShell\"]"),
        ["allowed_tools = PowerShell (default: []): adds it to what its desk Runs may call"]
    );
    assert_eq!(
        weakenings("allowed_tools = [\"mcp__ai6-theater__exec\"]"),
        [
            "allowed_tools = mcp__ai6-theater__exec (default: []): adds it to what its desk Runs may call"
        ]
    );
    assert!(
        weakenings("allowed_tools = [\"Bash\"]\ndenied_tools = [\"Bash\"]").is_empty(),
        "a deny rule beats the allow rule"
    );
}

#[test]
fn a_desk_run_on_a_remote_theater_may_read_it_but_not_run_or_write() {
    let environment = BTreeMap::from([
        ("AI6_THEATER_MCP_URL".to_owned(), "http://b/mcp".to_owned()),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "b".to_owned()),
    ]);
    let flags = |commands: bool, settings: &ClaudeSettings| {
        let mut argv = Vec::new();
        add_field_tools(
            &mut argv,
            &environment,
            settings,
            commands,
            &RunNetwork::default(),
        );
        field_flags(&argv)
    };
    let tasks = "TodoWrite,TaskCreate,TaskGet,TaskList,TaskUpdate";
    let own = "Bash,PowerShell,Edit,Write,NotebookEdit,Read,Glob,Grep";
    assert_eq!(
        flags(false, &ClaudeSettings::default()),
        (
            tasks.to_owned(),
            format!(
                "WebFetch,WebSearch,Agent,mcp__ai6-theater__exec,\
                     mcp__ai6-theater__fs_write,mcp__ai6-theater__edit,\
                     mcp__ai6-theater__apply_patch,{own}"
            ),
            format!("mcp__ai6-theater,{tasks}"),
        )
    );
    assert_eq!(
        flags(true, &ClaudeSettings::default()).1,
        format!("WebFetch,WebSearch,Agent,{own}"),
        "field keeps every Theater tool"
    );
    let consent = ClaudeSettings {
        allowed_tools: vec!["mcp__ai6-theater__exec".to_owned(), "Bash".to_owned()],
        denied_tools: Vec::new(),
    };
    let (offered, denied, _) = flags(false, &consent);
    assert_eq!(
        denied,
        format!(
            "WebFetch,WebSearch,Agent,mcp__ai6-theater__fs_write,mcp__ai6-theater__edit,\
                 mcp__ai6-theater__apply_patch,{own}"
        ),
        "a rule lifts the Theater tool it names, and never Claude's own shell on the Station"
    );
    assert_eq!(offered, tasks);
}

#[test]
fn a_run_held_to_its_plan_reads_and_calls_ai6_and_a_resume_at_field_has_its_tools() {
    let flags = flags_at(
        ai6::READ_CLEARANCE,
        "allowed_tools = [\"Bash\", \"Edit(/**)\"]
",
    );
    assert_eq!(flags[0].0, "Read,Glob,Grep", "nothing offered but reading");
    assert_eq!(
        flags[0].2, "mcp__ai6-cables,Read(/**)",
        "reading is rooted at the working directory, and no setting adds to it"
    );
    for denied in [
        "Edit",
        "Write",
        "NotebookEdit",
        "Bash",
        "PowerShell",
        "TodoWrite",
    ] {
        assert!(
            flags[0].1.split(',').any(|tool| tool == denied),
            "{denied} denied by name: {}",
            flags[0].1
        );
    }
    assert_eq!(
        flags[1], flags[0],
        "a resume held to the plan is held the same"
    );
    let field = flags_at("field", "");
    assert_eq!(
        field[1].0,
        format!("{DEFAULT_OFFERED},ToolSearch"),
        "a resume at field gets the Mission's tools"
    );
    assert!(field[1].2.contains("Edit(/**)") && field[1].2.contains("Bash"));
}

#[test]
fn this_handler_can_hold_a_run_to_its_plan() {
    let handler = ClaudeHandler::try_from(ClaudeConfig::default()).unwrap();
    assert_eq!(handler.read_only_refusal().unwrap(), None);
    assert_eq!(handler.assistant_tool_limit().unwrap(), None);
    for clearance in ["read", "desk", "field", "00"] {
        assert_eq!(
            handler.clearance_refusal(clearance.to_owned()).unwrap(),
            None
        );
    }
}

#[test]
fn a_desk_run_without_a_station_has_no_server_and_no_command_tool() {
    let mut argv = Vec::new();
    add_settings(
        &mut argv,
        &BTreeMap::new(),
        "wd",
        Mode {
            project_settings: false,
            project_mcp: false,
            answer_only: false,
            commands: false,
            reads_only: false,
            web: &RunNetwork::default(),
        },
        &ClaudeSettings::default(),
        None,
        &RunOverlays::default(),
    )
    .unwrap();
    let (offered, denied, allowed) = field_flags(&argv);
    assert_eq!(offered, DESK_OFFERED);
    assert_eq!(denied, "WebFetch,WebSearch,Agent,Bash,PowerShell");
    assert_eq!(allowed, DESK_ALLOWED);
}

/// The argv `add_settings` builds for a Mission Run holding the Station's Cable server, at the
/// clearance whose mode is given.
fn argv_of_mode(commands: bool, reads_only: bool) -> Vec<String> {
    let mut argv = Vec::new();
    add_settings(
        &mut argv,
        &cable_environment(),
        "wd",
        Mode {
            project_settings: false,
            project_mcp: false,
            answer_only: false,
            commands,
            reads_only,
            web: &RunNetwork::default(),
        },
        &ClaudeSettings::default(),
        None,
        &RunOverlays::default(),
    )
    .unwrap();
    argv
}

#[test]
fn a_desk_run_reads_only_under_its_working_directory() {
    let allowed = |argv: &[String]| {
        flag(argv, "--allowedTools")
            .unwrap()
            .split(',')
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let desk = allowed(&argv_of_mode(false, false));
    assert!(
        desk.iter().any(|rule| rule == READ_WITHIN_CHECKOUT),
        "{desk:?}"
    );
    for bare in ["Read", "Glob", "Grep"] {
        assert!(
            !desk.iter().any(|rule| rule == bare),
            "a bare {bare} reads any file the Station user can: {desk:?}"
        );
    }
    // A field Run has a shell, which the working directory's rules do not bound anyway.
    let field = allowed(&argv_of_mode(true, false));
    assert!(
        ["Read", "Glob", "Grep"]
            .iter()
            .all(|bare| field.iter().any(|rule| rule == bare)),
        "{field:?}"
    );
}

#[test]
fn a_desk_run_loads_no_settings_of_the_station_user_and_the_projects_only_when_allowed() {
    let sources = |commands: bool, project: bool, mcp: bool| {
        let mut argv = Vec::new();
        add_settings(
            &mut argv,
            &cable_environment(),
            "wd",
            Mode {
                project_settings: project,
                project_mcp: mcp,
                answer_only: false,
                commands,
                reads_only: false,
                web: &RunNetwork::default(),
            },
            &ClaudeSettings::default(),
            None,
            &RunOverlays::default(),
        )
        .unwrap();
        let strict = argv.iter().any(|a| a == "--strict-mcp-config");
        let flags: Vec<_> = argv
            .iter()
            .enumerate()
            .filter(|(_, a)| a.starts_with("--setting-sources"))
            .map(|(i, a)| {
                if a == "--setting-sources" {
                    format!("{a} {}", argv[i + 1])
                } else {
                    a.clone()
                }
            })
            .collect();
        (flags, strict)
    };
    assert_eq!(
        sources(false, false, false),
        (vec!["--setting-sources=".to_owned()], true)
    );
    assert_eq!(
        sources(false, true, false),
        (vec!["--setting-sources=project".to_owned()], true)
    );
    assert_eq!(
        sources(false, true, true),
        (vec!["--setting-sources=project".to_owned()], false)
    );
    // A field Run's shell reads anything, so its sources stay as they were.
    assert_eq!(
        sources(true, false, false),
        (vec!["--setting-sources user".to_owned()], true)
    );
}

#[test]
fn a_read_clearance_run_loads_no_settings_of_the_station_user() {
    let argv = argv_of_mode(false, true);
    assert!(
        !argv.windows(2).any(|pair| pair[0] == "--setting-sources"
            && pair[1].split(',').any(|source| source == "user")),
        "{argv:?}"
    );
    assert!(
        argv.iter().any(|argument| argument == "--setting-sources="),
        "an empty source list loads no user, project or local settings: {argv:?}"
    );
    assert!(
        argv.iter()
            .any(|argument| argument == "--strict-mcp-config"),
        "{argv:?}"
    );
    assert_eq!(
        flag(&argv, "--allowedTools").as_deref(),
        Some("mcp__ai6-cables,Read(/**)")
    );
}

#[test]
fn answer_only_and_assistant_flags_do_not_depend_on_the_clearance() {
    let flags = |commands: bool, answer_only: bool, assistant: Option<&AssistantMode>| {
        let mut argv = Vec::new();
        add_settings(
            &mut argv,
            &assistant_environment(),
            "wd",
            Mode {
                project_settings: false,
                project_mcp: false,
                answer_only,
                commands,
                reads_only: false,
                web: &RunNetwork::default(),
            },
            &ClaudeSettings::default(),
            assistant,
            &RunOverlays::default(),
        )
        .unwrap();
        argv
    };
    assert_eq!(flags(true, true, None), flags(false, true, None));
    let mode = AssistantMode::moneypenny();
    assert_eq!(
        flags(true, false, Some(&mode)),
        flags(false, false, Some(&mode))
    );
}

#[test]
fn handler_settings_it_cannot_read_are_refused() {
    for text in [
        "allowed = [\"Bash\"]",
        "allowed_tools = \"Bash\"",
        "allowed_tools = [\"--dangerously-skip-permissions\"]",
        "denied_tools = [\"\"]",
    ] {
        let refused = read_config(text).and_then(|config| {
            ClaudeHandler::try_from(config)
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
        assert!(refused.is_err(), "{text} was accepted");
    }
}

#[test]
fn answer_only_and_assistant_runs_ignore_the_settings() {
    let settings = ClaudeSettings {
        allowed_tools: vec!["WebFetch".to_owned()],
        denied_tools: vec!["Read".to_owned()],
    };
    let flags =
        |answer_only: bool, assistant: Option<&AssistantMode>, settings: &ClaudeSettings| {
            let mut argv = Vec::new();
            add_settings(
                &mut argv,
                &assistant_environment(),
                "wd",
                Mode {
                    project_settings: false,
                    project_mcp: false,
                    answer_only,
                    commands: true,
                    reads_only: false,
                    web: &RunNetwork::default(),
                },
                settings,
                assistant,
                &RunOverlays::default(),
            )
            .unwrap();
            argv
        };
    let answer_only = flags(true, None, &settings);
    assert_eq!(answer_only, flags(true, None, &ClaudeSettings::default()));
    assert!(
        !answer_only
            .iter()
            .any(|argument| argument == "--permission-mode")
    );
    let (_, _, mode) = script_mode("denied", &[], false);
    assert_eq!(
        flags(false, Some(&mode), &settings),
        flags(false, Some(&mode), &ClaudeSettings::default())
    );
}
