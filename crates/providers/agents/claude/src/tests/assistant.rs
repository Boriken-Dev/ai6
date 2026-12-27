//! An assistant's Run: its tools, scripts, sandbox and skills.

use super::*;

/// `--tools ""` removes every built-in tool and does not touch MCP tools;
/// `--disallowedTools` with a bare name removes that tool; `--allowedTools` lets a tool run
/// without a prompt; `--strict-mcp-config` keeps only `--mcp-config`'s servers;
/// `--restricted` removes command tools and WebFetch and loads only managed settings and
/// `--settings` (Claude Code CLI reference, code.claude.com/docs/en/cli-reference,
/// read 2026-10-26).
#[test]
fn an_assistant_has_only_its_mcp_servers_and_no_built_in_tool_on_start_and_resume() {
    let environment = assistant_environment();
    let terminal = ProcessTerminal::new();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-assistant-fixture".to_owned(),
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
                mission_id: "assistant-conversation".parse().unwrap(),
                agent_id: "moneypenny".to_owned(),
                prompt: "Which Stations are busy?".to_owned(),
                initial_context: vec!["You are Moneypenny.".to_owned()],
                working_directory: working_directory.clone(),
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
    read_to_completion(&started);
    started.close().unwrap();
    let resumed = handler
        .resume(
            AgentResume {
                clearance: "desk".to_owned(),
                mission_id: "assistant-conversation".parse().unwrap(),
                run_id: RunId::try_new("claude-assistant-run").unwrap(),
                message: Some("And now?".to_owned()),
                working_directory,
                environment,
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: true,
                project_mcp: true,
                answer_only: false,
                assistant: Some(AssistantMode::moneypenny()),
                initial_context: vec!["You are Moneypenny.".to_owned()],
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
    assert_eq!(
        *terminal.contexts.lock().unwrap(),
        [
            Some("You are Moneypenny.".to_owned()),
            Some("You are Moneypenny.".to_owned())
        ]
    );
    let specs = terminal.specs.lock().unwrap();
    assert_eq!(specs.len(), 2);
    for spec in specs.iter() {
        let argv = &spec.argv;
        let after = |flag: &str| {
            let position = argv.iter().position(|a| a == flag).unwrap_or_else(|| {
                panic!("{flag} missing from {argv:?}");
            });
            argv[position + 1].clone()
        };
        assert!(argv.iter().any(|a| a == "--restricted"), "{argv:?}");
        assert!(argv.iter().any(|a| a == "--tools="), "{argv:?}");
        assert!(argv.iter().any(|a| a == "--strict-mcp-config"), "{argv:?}");
        assert_eq!(after("--setting-sources"), "user");
        assert_eq!(after("--disallowedTools"), ASSISTANT_DENIED);
        assert!(!ASSISTANT_DENIED.contains("mcp__"));
        assert_eq!(
            spec.env
                .as_ref()
                .unwrap()
                .get(DISABLE_ADVISOR_ENV)
                .map(String::as_str),
            Some("1"),
            "no server-side advisor"
        );
        assert_eq!(
            spec.env
                .as_ref()
                .unwrap()
                .get(DISABLE_AUTO_MEMORY_ENV)
                .map(String::as_str),
            Some("1"),
            "no auto memory beside hers"
        );
        assert!(!argv.iter().any(|a| a == "--permission-mode"), "{argv:?}");
        assert_eq!(after("--allowedTools"), "mcp__moneypenny");
        let servers: Value = serde_json::from_str(&after("--mcp-config")).unwrap();
        assert_eq!(
            servers,
            json!({"mcpServers": {"moneypenny": {
                "type": "http",
                "url": "${AI6_MONEYPENNY_MCP_URL}",
                "headers": {"Authorization": "Bearer ${AI6_MONEYPENNY_MCP_TOKEN}"}
            }}}),
            "only Moneypenny's server, the Cable server of the environment left out"
        );
        assert_eq!(
            argv.iter().filter(|a| *a == "--mcp-config").count(),
            1,
            "{argv:?}"
        );
        assert!(!argv.iter().any(|a| a == "--settings"), "no gate to pass");
        assert!(
            argv.iter()
                .all(|a| !a.starts_with("--append-system-prompt=")),
            "the instructions go through a file"
        );
        assert!(
            !argv.iter().any(|a| a.contains("conversation-token")),
            "the token stays in the environment"
        );
    }
}

/// Measured with Claude Code 2.1.310 against a loopback stand-in for the API: under these
/// flags Write and Edit under `personal/` ran, and Write to another directory, to the
/// working directory's own `CLAUDE.md`, to `personal/.git/hooks` and to `personal/../x`
/// were denied, as was Read outside the working directory.
#[test]
fn an_assistant_with_files_gets_the_file_tools_under_dont_ask_on_start_and_resume() {
    let environment = assistant_environment();
    let terminal = ProcessTerminal::new();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-assistant-fixture".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let working_directory = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let context_directory = tempfile::tempdir().unwrap();
    let context_path = context_directory.path().join("assistant-context.md");
    std::fs::write(&context_path, "her notes").unwrap();
    let context = context_path.to_string_lossy().into_owned();
    let mode = AssistantMode {
        files: vec!["personal".to_owned(), "scratch".to_owned()],
        context_file: Some(context.clone()),
        ..AssistantMode::moneypenny()
    };
    let started = handler
        .start(
            AgentStart {
                mission_id: "assistant-conversation".parse().unwrap(),
                agent_id: "moneypenny".to_owned(),
                prompt: "Remember that I like tables.".to_owned(),
                initial_context: Vec::new(),
                working_directory: working_directory.clone(),
                clearance: "desk".to_owned(),
                environment: environment.clone(),
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: Some(mode.clone()),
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
                clearance: "desk".to_owned(),
                mission_id: "assistant-conversation".parse().unwrap(),
                run_id: RunId::try_new("claude-assistant-run").unwrap(),
                message: Some("And now?".to_owned()),
                working_directory,
                environment,
                model: None,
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
    read_to_completion(&resumed);
    resumed.close().unwrap();
    assert_eq!(
        *terminal.contexts.lock().unwrap(),
        [Some("her notes".to_owned()), Some("her notes".to_owned())]
    );
    let specs = terminal.specs.lock().unwrap();
    assert_eq!(specs.len(), 2);
    for spec in specs.iter() {
        let argv = &spec.argv;
        let after = |flag: &str| {
            let position = argv.iter().position(|a| a == flag).unwrap_or_else(|| {
                panic!("{flag} missing from {argv:?}");
            });
            argv[position + 1].clone()
        };
        assert!(argv.iter().any(|a| a == "--restricted"), "{argv:?}");
        assert!(!argv.iter().any(|a| a == "--tools="), "{argv:?}");
        assert_eq!(after("--tools"), "Read,Write,Edit,Glob,Grep");
        assert_eq!(after("--permission-mode"), "dontAsk");
        let denied = after("--disallowedTools");
        for tool in [
            "Bash",
            "PowerShell",
            "WebFetch",
            "WebSearch",
            "Task",
            "Skill",
            "Edit(**/.*)",
            "Edit(**/.*/**)",
        ] {
            assert!(denied.split(',').any(|name| name == tool), "{denied}");
        }
        for tool in ["Read", "Write", "Edit", "Glob", "Grep"] {
            assert!(!denied.split(',').any(|name| name == tool), "{denied}");
        }
        assert_eq!(
            after("--allowedTools"),
            "mcp__moneypenny,Read,Glob,Grep,Edit(/personal/**),Edit(/scratch/**)"
        );
        assert_eq!(after("--setting-sources"), "user");
        assert_eq!(
            argv.iter()
                .filter(|a| *a == "--append-system-prompt-file")
                .count(),
            1,
            "{argv:?}"
        );
        assert_eq!(
            spec.env
                .as_ref()
                .unwrap()
                .get("CLAUDE_CODE_DISABLE_AUTO_MEMORY")
                .map(String::as_str),
            Some("1")
        );
    }
}

#[test]
fn an_assistant_with_files_may_call_them_and_nothing_else_built_in() {
    let mode = AssistantMode {
        files: vec!["personal".to_owned()],
        ..AssistantMode::moneypenny()
    };
    for (mode, tool, ends) in [
        (mode.clone(), "Write", false),
        (mode.clone(), "Read", false),
        (mode, "Bash", true),
        (AssistantMode::moneypenny(), "Write", true),
    ] {
        let mut input =
            b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}\n".to_vec();
        input.extend_from_slice(
            format!(
                "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\
                     \"id\":\"t\",\"name\":\"{tool}\",\"input\":{{}}}}]}}}}\n"
            )
            .as_bytes(),
        );
        input.extend_from_slice(b"{\"type\":\"result\",\"result\":\"done\"}\n");
        let run = restricted_run(input, restriction(false, Some(&mode)));
        let kinds = std::iter::from_fn(|| run.next_event(400).unwrap())
            .map(|event| event.kind)
            .collect::<Vec<_>>();
        assert_eq!(
            kinds.contains(&"failed".to_owned()),
            ends,
            "{tool} with files {:?}: {kinds:?}",
            mode.files
        );
    }
}

#[test]
fn an_assistant_with_cable_grants_gets_the_cable_server_beside_her_own() {
    let mut environment = assistant_environment();
    let cables = AssistantMode::moneypenny().cables();
    let mut argv = Vec::new();
    assert!(
        add_assistant(&mut argv, &environment, "/wd", &cables).is_err(),
        "no Cable endpoint in the environment"
    );
    environment.insert(
        "AI6_ASSISTANT_CABLE_MCP_URL".to_owned(),
        "http://127.0.0.1:4100/mcp".to_owned(),
    );
    environment.insert(
        "AI6_ASSISTANT_CABLE_MCP_TOKEN".to_owned(),
        "cable-token".to_owned(),
    );
    let mut argv = Vec::new();
    add_assistant(&mut argv, &environment, "/wd", &cables).unwrap();
    let after = |flag: &str| {
        let position = argv.iter().position(|a| a == flag).unwrap();
        argv[position + 1].clone()
    };
    assert_eq!(after("--allowedTools"), "mcp__moneypenny,mcp__cables");
    let servers: Value = serde_json::from_str(&after("--mcp-config")).unwrap();
    assert_eq!(
        servers,
        json!({"mcpServers": {
            "moneypenny": {
                "type": "http",
                "url": "${AI6_MONEYPENNY_MCP_URL}",
                "headers": {"Authorization": "Bearer ${AI6_MONEYPENNY_MCP_TOKEN}"}
            },
            "cables": {
                "type": "http",
                "url": "${AI6_ASSISTANT_CABLE_MCP_URL}",
                "headers": {"Authorization": "Bearer ${AI6_ASSISTANT_CABLE_MCP_TOKEN}"}
            }
        }}),
        "a Mission's Cable server of the environment stays out"
    );
    assert!(!argv.iter().any(|a| a.contains("cable-token")));
}

/// Measured with Claude Code 2.1.311 against a loopback stand-in for the API: under
/// `--restricted` only a `--plugin-dir` plugin's skills loaded, and with
/// `disableSkillShellExecution` a skill's injected command was replaced, not run.
#[test]
fn an_assistant_with_skills_loads_only_its_plugin_directory_and_runs_no_command() {
    let environment = assistant_environment();
    let dir = std::env::temp_dir()
        .join("conversation")
        .join(".claude")
        .to_string_lossy()
        .into_owned();
    let skills = AssistantMode {
        skills: vec!["report-writer".to_owned(), "charts".to_owned()],
        skills_dir: Some(dir.clone()),
        ..AssistantMode::moneypenny()
    };
    let with_files = AssistantMode {
        files: vec!["personal".to_owned()],
        ..skills.clone()
    };
    let commands = AssistantMode {
        skill_commands: true,
        ..skills.clone()
    };
    for (mode, tools, allowed) in [
        (
            &skills,
            "Skill",
            "mcp__moneypenny,Skill(ai6:report-writer),Skill(ai6:charts)",
        ),
        (
            &with_files,
            "Read,Write,Edit,Glob,Grep,Skill",
            "mcp__moneypenny,Read,Glob,Grep,Edit(/personal/**),Skill(ai6:report-writer),\
                 Skill(ai6:charts)",
        ),
        (
            &commands,
            "Skill",
            "mcp__moneypenny,Skill(ai6:report-writer),Skill(ai6:charts)",
        ),
    ] {
        let mut argv = Vec::new();
        add_assistant(&mut argv, &environment, "/wd", mode).unwrap();
        let after = |flag: &str| {
            let position = argv.iter().position(|a| a == flag);
            position.map(|position| argv[position + 1].clone())
        };
        assert!(argv.iter().any(|a| a == "--restricted"), "{argv:?}");
        assert_eq!(after("--tools").as_deref(), Some(tools));
        assert_eq!(after("--permission-mode").as_deref(), Some("dontAsk"));
        let denied = after("--disallowedTools").unwrap();
        assert!(!denied.split(',').any(|tool| tool == "Skill"), "{denied}");
        for tool in ["Bash", "WebFetch", "Task", "Agent"] {
            assert!(denied.split(',').any(|name| name == tool), "{denied}");
        }
        assert_eq!(after("--allowedTools").as_deref(), Some(allowed));
        assert_eq!(after("--setting-sources").as_deref(), Some("user"));
        assert_eq!(after("--plugin-dir").as_deref(), Some(dir.as_str()));
        let settings = after("--settings");
        if mode.skill_commands {
            assert_eq!(settings, None, "{argv:?}");
        } else {
            assert_eq!(
                serde_json::from_str::<Value>(&settings.unwrap()).unwrap(),
                json!({"disableSkillShellExecution": true})
            );
        }
    }
    let mut nowhere = skills.clone();
    nowhere.skills_dir = None;
    let mut argv = Vec::new();
    assert!(add_assistant(&mut argv, &environment, "/wd", &nowhere).is_err());
    assert!(argv.is_empty());

    // The tripwire lets `Skill` through only for a mode with skills.
    for (mode, ends) in [(&skills, false), (&AssistantMode::moneypenny(), true)] {
        let mut input =
            b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}\n".to_vec();
        input.extend_from_slice(
            b"{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\
                  \"id\":\"t\",\"name\":\"Skill\",\"input\":{\"skill\":\"ai6:charts\"}}]}}\n",
        );
        input.extend_from_slice(b"{\"type\":\"result\",\"result\":\"done\"}\n");
        let run = restricted_run(input, restriction(false, Some(mode)));
        let kinds = std::iter::from_fn(|| run.next_event(400).unwrap())
            .map(|event| event.kind)
            .collect::<Vec<_>>();
        assert_eq!(kinds.contains(&"failed".to_owned()), ends, "{kinds:?}");
    }
}

#[test]
fn skills_beside_scripts_share_one_settings_value() {
    let environment = assistant_environment();
    let mode = AssistantMode {
        interpreters: vec!["python3".to_owned()],
        files: vec!["personal".to_owned()],
        skills: vec!["charts".to_owned()],
        skills_dir: Some(
            std::env::temp_dir()
                .join("conversation")
                .join(".claude")
                .to_string_lossy()
                .into_owned(),
        ),
        ..AssistantMode::moneypenny()
    };
    let mut argv = Vec::new();
    add_assistant(&mut argv, &environment, "/wd", &mode).unwrap();
    let flags: Vec<usize> = argv
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == "--settings")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(flags.len(), 1, "one --settings: {argv:?}");
    let settings: Value = serde_json::from_str(&argv[flags[0] + 1]).unwrap();
    assert_eq!(settings["sandbox"]["enabled"], true);
    assert_eq!(settings["disableSkillShellExecution"], true);
    let tools = &argv[argv.iter().position(|a| a == "--tools").unwrap() + 1];
    assert_eq!(tools, "Read,Write,Edit,Glob,Grep,Bash,Skill");
}

#[test]
fn an_assistant_mode_the_handler_cannot_confine_is_refused() {
    let environment = assistant_environment();
    let mut skills = AssistantMode::moneypenny();
    skills.skills.push("pdf".to_owned());
    let mut wildcard = AssistantMode::moneypenny();
    wildcard.network.allowed_hosts.push("*".to_owned());
    let mut path = AssistantMode::moneypenny();
    path.interpreters.push("/bin/sh".to_owned());
    for mode in [skills, wildcard, path] {
        let mut argv = Vec::new();
        assert!(add_assistant(&mut argv, &environment, "/wd", &mode).is_err());
        assert!(argv.is_empty());
    }
    let mut argv = Vec::new();
    assert!(
        add_assistant(
            &mut argv,
            &BTreeMap::new(),
            "/wd",
            &AssistantMode::moneypenny()
        )
        .is_err(),
        "no endpoint in the environment"
    );
}

/// The argv and environment Claude Code is started with for `mode`.
fn started_with(
    working_directory: &str,
    mode: AssistantMode,
) -> (Vec<String>, BTreeMap<String, String>) {
    let mut environment = assistant_environment();
    environment.insert("ANTHROPIC_API_KEY".to_owned(), "model-key".to_owned());
    environment.insert("LANG".to_owned(), "C".to_owned());
    // The desk gives each conversation its own configuration directory; the handler denies
    // reading it and hides the variable from scripts.
    environment.insert(
        "CLAUDE_CONFIG_DIR".to_owned(),
        format!("{working_directory}.config"),
    );
    let terminal = ProcessTerminal::new();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-assistant-fixture".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let started = handler
        .start(
            AgentStart {
                mission_id: "assistant-conversation".parse().unwrap(),
                agent_id: "moneypenny".to_owned(),
                prompt: "Work it out.".to_owned(),
                initial_context: Vec::new(),
                working_directory: working_directory.to_owned(),
                clearance: "desk".to_owned(),
                environment,
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: Some(mode),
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
    let spec = terminal.specs.lock().unwrap().remove(0);
    (spec.argv, spec.env.unwrap())
}

/// The string members of a JSON array.
fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .map(|item| item.as_str().unwrap_or_default().to_owned())
        .collect()
}

/// Each network policy with and without scripts, as code.claude.com/docs/en/sandboxing,
/// /permissions and /settings-reference describe the flags and keys. Reads are denied
/// everywhere but the working directory and the platform's paths an interpreter needs, and
/// with no deny list nothing is refused, under `open` too.
#[test]
fn scripts_and_the_network_policy_give_exactly_their_tools_rules_and_sandbox() {
    let files = "mcp__moneypenny,Read,Glob,Grep,Edit(/personal/**),Edit(/scratch/**)";
    let dots = "Edit(**/.*),Edit(**/.*/**)";
    // (policy, hosts, scripts, --tools, --disallowedTools, --allowedTools, WebFetch off)
    let cases = [
        (
            "limited",
            &["docs.python.org", "*.pypi.org"][..],
            true,
            "Read,Write,Edit,Glob,Grep,Bash,WebFetch",
            format!("PowerShell,NotebookEdit,WebSearch,Task,Agent,TodoWrite,Skill,{dots}"),
            format!(
                "{files},Bash(python3 *),WebFetch(domain:docs.python.org),\
                     WebFetch(domain:*.pypi.org)"
            ),
            false,
        ),
        (
            "limited",
            &["docs.python.org", "*.pypi.org"][..],
            false,
            "Read,Write,Edit,Glob,Grep,WebFetch",
            format!("Bash,PowerShell,NotebookEdit,WebSearch,Task,Agent,TodoWrite,Skill,{dots}"),
            format!("{files},WebFetch(domain:docs.python.org),WebFetch(domain:*.pypi.org)"),
            false,
        ),
        (
            "denied",
            &[][..],
            true,
            "Read,Write,Edit,Glob,Grep,Bash",
            format!(
                "PowerShell,NotebookEdit,WebFetch,WebSearch,Task,Agent,TodoWrite,Skill,{dots}"
            ),
            format!("{files},Bash(python3 *)"),
            true,
        ),
        (
            "denied",
            &[][..],
            false,
            "Read,Write,Edit,Glob,Grep",
            format!(
                "Bash,PowerShell,NotebookEdit,WebFetch,WebSearch,Task,Agent,TodoWrite,Skill,\
                     {dots}"
            ),
            files.to_owned(),
            true,
        ),
        (
            "open",
            &[][..],
            true,
            "Read,Write,Edit,Glob,Grep,Bash,WebFetch,WebSearch",
            format!("PowerShell,NotebookEdit,Task,Agent,TodoWrite,Skill,{dots}"),
            format!("{files},Bash(python3 *),WebFetch(domain:*),WebSearch"),
            false,
        ),
        (
            "open",
            &[][..],
            false,
            "Read,Write,Edit,Glob,Grep,WebFetch,WebSearch",
            format!("Bash,PowerShell,NotebookEdit,Task,Agent,TodoWrite,Skill,{dots}"),
            format!("{files},WebFetch(domain:*),WebSearch"),
            false,
        ),
    ];
    for (policy, hosts, scripts, tools, denied, allowed, fetch_off) in cases {
        let case = format!("{policy} {hosts:?} scripts={scripts}");
        let (working_directory, _home, mode) = script_mode(policy, hosts, scripts);
        let (argv, environment) = started_with(&working_directory, mode);
        assert_eq!(flag(&argv, "--tools").as_deref(), Some(tools), "{case}");
        assert_eq!(flag(&argv, "--permission-mode").as_deref(), Some("dontAsk"));
        assert_eq!(flag(&argv, "--disallowedTools"), Some(denied), "{case}");
        assert_eq!(flag(&argv, "--allowedTools"), Some(allowed), "{case}");
        assert_eq!(
            environment.get(DISABLE_WEB_FETCH_ENV).map(String::as_str),
            fetch_off.then_some("1"),
            "{case}"
        );
        // `--settings` is present when there is a sandbox (scripts) or a WebFetch gate
        // (any policy but `denied`); `denied` with no scripts has neither.
        let has_settings = scripts || policy != "denied";
        let settings = settings_of(&argv);
        assert_eq!(settings.is_some(), has_settings, "{case}");
        let Some(settings) = settings else {
            continue;
        };
        let under = |path: &str| {
            std::path::Path::new(&working_directory)
                .join(path)
                .to_string_lossy()
                .into_owned()
        };
        if scripts {
            let fs = &settings["sandbox"]["filesystem"];
            assert_eq!(settings["sandbox"]["enabled"], json!(true), "{case}");
            assert_eq!(
                settings["sandbox"]["failIfUnavailable"],
                json!(true),
                "{case}"
            );
            let deny_read = strings(&fs["denyRead"]);
            assert_eq!(deny_read[0], "/", "reads denied everywhere: {case}");
            let station =
                programs::station_paths(std::path::Path::new(&working_directory), &[], &[]);
            assert!(!station.is_empty(), "{case}");
            for path in station {
                let path = path.to_string_lossy().into_owned();
                assert!(deny_read.contains(&path), "{case}: {path} denied again");
            }
            let allow_read = strings(&fs["allowRead"]);
            assert!(
                allow_read.contains(&working_directory),
                "{case}: {allow_read:?}"
            );
            for root in script_read_roots(std::env::consts::OS) {
                assert!(allow_read.contains(&(*root).to_owned()), "{case}: {root}");
            }
            for wide in [
                "/etc",
                "/opt",
                "/dev",
                "/var",
                "/Library",
                "/proc",
                "/private/var/db",
            ] {
                assert!(
                    !allow_read.iter().any(|dir| dir == wide),
                    "{case}: {wide} is not re-opened whole"
                );
            }
            assert_eq!(
                strings(&fs["allowWrite"]),
                [under("personal"), under("scratch")],
                "{case}"
            );
            let deny_write = strings(&fs["denyWrite"]);
            for path in [
                under("shared"),
                under("CLAUDE.md"),
                under("AGENTS.md"),
                under(".claude"),
                under(".git"),
                under("personal/.git"),
                under("scratch/.git"),
            ] {
                assert!(deny_write.contains(&path), "{case}: {path}");
            }
            let listed: &[&str] = match policy {
                "limited" => hosts,
                "open" => &["*"],
                _ => &[],
            };
            assert_eq!(
                strings(&settings["sandbox"]["network"]["allowedDomains"]),
                listed,
                "{case}"
            );
            assert!(
                strings(&settings["sandbox"]["network"]["deniedDomains"]).is_empty(),
                "{case}: no deny list, nothing denied"
            );
            assert_eq!(
                settings["sandbox"]["network"]["strictAllowlist"],
                json!(true),
                "{case}"
            );
            let hidden: Vec<String> = settings["sandbox"]["credentials"]["envVars"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| entry["name"].as_str().unwrap().to_owned())
                .collect();
            for name in [
                "ANTHROPIC_API_KEY",
                "AI6_MONEYPENNY_MCP_TOKEN",
                "CLAUDE_CONFIG_DIR",
            ] {
                assert!(hidden.contains(&name.to_owned()), "{case}: {name} hidden");
            }
            let files: Vec<String> = settings["sandbox"]["credentials"]["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| entry["path"].as_str().unwrap().to_owned())
                .collect();
            assert!(
                files.iter().any(|path| path.ends_with(".config")),
                "{case}: the config dir is a denied file: {files:?}"
            );
            assert_eq!(
                settings["permissions"]["blockReadsOutsideWorkingDirectories"],
                json!(true),
                "{case}"
            );
        } else {
            assert!(
                settings.get("sandbox").is_none(),
                "no sandbox without scripts: {case}"
            );
        }
        // Every policy but `denied` gates WebFetch; with no deny list it passes none.
        let hooks = settings.pointer("/hooks/PreToolUse");
        if policy == "denied" {
            assert!(hooks.is_none(), "no WebFetch under denied: {case}");
        } else {
            let args = strings(&hooks.unwrap()[0]["hooks"][0]["args"]);
            assert_eq!(&args[..2], ["assistant", "web-gate"], "{case}");
            assert!(
                !args.iter().any(|arg| arg == "--deny"),
                "{case}: no deny list"
            );
            assert_eq!(
                args.iter().any(|arg| arg == "--hosts"),
                policy == "limited",
                "{case}: an allow list only under limited"
            );
        }
        assert!(
            !argv
                .iter()
                .any(|a| a.contains("conversation-token") || a.contains("model-key")),
            "secrets stay out of the command line: {case}"
        );
    }
}

/// Without a workspace, scripts and the web still get their tools, and an assistant whose
/// network reaches no host and runs no script keeps `--tools=` with no permission mode.
#[test]
fn scripts_without_a_workspace_and_a_mode_with_nothing_built_in() {
    let mode = AssistantMode {
        interpreters: vec!["python3".to_owned(), "node".to_owned()],
        network: ai6::RunNetwork {
            policy: ai6::NetworkPolicy::Limited,
            allowed_hosts: vec!["docs.python.org".to_owned()],
            ..Default::default()
        },
        ..AssistantMode::moneypenny()
    };
    let (argv, environment) = started_with("/conversation", mode);
    assert_eq!(flag(&argv, "--tools").as_deref(), Some("Bash,WebFetch"));
    assert_eq!(
        flag(&argv, "--allowedTools").as_deref(),
        Some("mcp__moneypenny,Bash(python3 *),Bash(node *),WebFetch(domain:docs.python.org)")
    );
    assert!(
        !flag(&argv, "--disallowedTools")
            .unwrap()
            .contains("Edit(**/.*)")
    );
    let settings: Value = serde_json::from_str(&flag(&argv, "--settings").unwrap()).unwrap();
    // No workspace: nothing writable, but reads are still denied everywhere but the system
    // directories, and the WebFetch gate still applies.
    assert_eq!(settings["sandbox"]["filesystem"]["allowWrite"], json!([]));
    assert_eq!(settings["sandbox"]["filesystem"]["denyRead"][0], json!("/"));
    let allow_read = strings(&settings["sandbox"]["filesystem"]["allowRead"]);
    for root in script_read_roots(std::env::consts::OS) {
        assert!(allow_read.contains(&(*root).to_owned()), "{root}");
    }
    assert!(
        settings.pointer("/hooks/PreToolUse").is_some(),
        "the web gate"
    );
    assert_eq!(environment.get(DISABLE_WEB_FETCH_ENV), None);

    let (argv, environment) = started_with("/conversation", AssistantMode::moneypenny());
    assert!(argv.iter().any(|a| a == "--tools="), "{argv:?}");
    assert_eq!(flag(&argv, "--permission-mode"), None);
    assert_eq!(flag(&argv, "--settings"), None);
    assert_eq!(
        environment.get(DISABLE_WEB_FETCH_ENV).map(String::as_str),
        Some("1"),
        "limited with no host reaches nothing"
    );
}

#[test]
fn managed_settings_are_found_in_each_platforms_system_directory() {
    let only = |wanted: &'static str| move |path: &std::path::Path| path.ends_with(wanted);
    assert_eq!(
        managed_settings_at("linux", only("managed-settings.json")),
        Some(std::path::PathBuf::from(
            "/etc/claude-code/managed-settings.json"
        ))
    );
    assert_eq!(
        managed_settings_at("macos", only("managed-settings.d")),
        Some(
            std::path::Path::new("/Library/Application Support/ClaudeCode")
                .join("managed-settings.d")
        )
    );
    assert!(managed_settings_at("windows", only("managed-settings.json")).is_some());
    assert_eq!(
        managed_settings_at("linux", |_: &std::path::Path| false),
        None
    );
    assert_eq!(
        managed_settings_at("freebsd", |_: &std::path::Path| true),
        None
    );
}

/// Reads are denied everywhere but the sandbox's own relay sockets in `/tmp`, and, with a
/// temporary directory of the Run's own, the relay sockets there, by name: the whole
/// directory is not re-opened (that covers the writable `$TMPDIR` read-only and `bwrap`
/// fails to start).
#[test]
fn the_network_relay_sockets_are_the_only_temp_paths_reopened() {
    let (working_directory, _, mode) = script_mode("limited", &["docs.python.org"], true);
    let mut environment = assistant_environment();
    let base = std::env::temp_dir()
        .join("conv.t")
        .to_string_lossy()
        .into_owned();
    environment.insert("CLAUDE_CODE_TMPDIR".to_owned(), base.clone());
    let settings: Value = serde_json::from_str(
        &script_settings(&mode, &working_directory, &environment)
            .unwrap()
            .to_text(),
    )
    .unwrap();
    let allow_read = strings(&settings["sandbox"]["filesystem"]["allowRead"]);
    let under = |name: &str| {
        std::path::Path::new(&base)
            .join(name)
            .to_string_lossy()
            .into_owned()
    };
    assert!(
        allow_read.contains(&under("claude-http-*.sock")),
        "{allow_read:?}"
    );
    assert!(
        allow_read.contains(&under("srt-mux-*.sock")),
        "{allow_read:?}"
    );
    assert!(
        !allow_read.contains(&base),
        "not the whole directory: {allow_read:?}"
    );
    if cfg!(target_os = "linux") {
        assert!(allow_read.contains(&"/tmp/claude-http-*.sock".to_owned()));
        assert!(!allow_read.contains(&"/tmp".to_owned()), "not all of /tmp");
    }
}

/// A deny list reaches the sandbox as the names and single addresses it holds and the
/// WebFetch gate whole; with scripts that reach a host, a network or a range category is
/// refused, since the sandbox's proxy matches names and single addresses only (measured with
/// Claude Code 2.1.310: `127.0.0.0/8` in `deniedDomains` left `127.0.0.2` reachable).
#[test]
fn a_deny_list_reaches_the_sandbox_and_the_gate_and_a_range_with_scripts_is_refused() {
    let (working_directory, _, mut mode) = script_mode("open", &[], true);
    mode.network.denied = vec![
        "metadata".to_owned(),
        "intranet.example".to_owned(),
        "192.0.2.7".to_owned(),
    ];
    let (argv, _) = started_with(&working_directory, mode.clone());
    let settings = settings_of(&argv).unwrap();
    assert_eq!(
        strings(&settings["sandbox"]["network"]["deniedDomains"]),
        [
            "100.100.100.200",
            "168.63.129.16",
            "169.254.169.254",
            "192.0.0.192",
            "192.0.2.7",
            "[fd00:ec2::254]",
            "intranet.example",
            "metadata.google.internal",
        ]
    );
    let args = strings(&settings.pointer("/hooks/PreToolUse").unwrap()[0]["hooks"][0]["args"]);
    let at = args.iter().position(|arg| arg == "--deny").unwrap();
    assert_eq!(args[at + 1], "metadata,intranet.example,192.0.2.7");

    for range in ["loopback", "private", "10.0.0.0/8"] {
        let mut ranged = mode.clone();
        ranged.network.denied = vec![range.to_owned()];
        let mut argv = Vec::new();
        let error = add_assistant(
            &mut argv,
            &assistant_environment(),
            &working_directory,
            &ranged,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("by name and by single address"),
            "{range}: {error}"
        );
        // Without scripts only the gate holds the list, and it resolves names itself.
        ranged.interpreters.clear();
        let mut argv = Vec::new();
        add_assistant(
            &mut argv,
            &assistant_environment(),
            &working_directory,
            &ranged,
        )
        .unwrap();
        // A network that reaches nothing cannot reach a range either.
        let mut quiet = mode.clone();
        quiet.network.policy = ai6::NetworkPolicy::Denied;
        quiet.network.denied = vec![range.to_owned()];
        let mut argv = Vec::new();
        add_assistant(
            &mut argv,
            &assistant_environment(),
            &working_directory,
            &quiet,
        )
        .unwrap();
    }
}

/// A variable `credentials.envVars` cannot name would reach scripts, so the start is
/// refused rather than the variable silently left visible.
#[test]
fn an_environment_variable_the_sandbox_cannot_hide_is_refused() {
    let (working_directory, _, mode) = script_mode("limited", &[], true);
    let mut environment = assistant_environment();
    environment.insert("SECRET-TOKEN".to_owned(), "x".to_owned());
    let mut argv = Vec::new();
    let error = add_assistant(&mut argv, &environment, &working_directory, &mode).unwrap_err();
    assert!(error.to_string().contains("SECRET-TOKEN"), "{error}");
    let mut unsandboxed = mode.clone();
    unsandboxed.unsandboxed = true;
    let mut argv = Vec::new();
    add_assistant(&mut argv, &environment, &working_directory, &unsandboxed).unwrap();
}

/// The configuration directory the desk sets is denied to scripts twice over: it is not in
/// `allowRead` (reads are denied everywhere else), and it is a `credentials.files` deny
/// entry, so a stored login and other conversations' transcripts stay unreadable.
#[test]
fn the_config_directory_is_denied_to_scripts() {
    let (working_directory, _, mode) = script_mode("denied", &[], true);
    let (argv, _) = started_with(&working_directory, mode);
    let settings: Value = serde_json::from_str(&flag(&argv, "--settings").unwrap()).unwrap();
    let allow_read = strings(&settings["sandbox"]["filesystem"]["allowRead"]);
    let config = format!("{working_directory}.config");
    assert!(
        !allow_read.contains(&config),
        "the config dir is not readable: {allow_read:?}"
    );
    let files: Vec<String> = settings["sandbox"]["credentials"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        files.contains(&config),
        "the config dir is a denied file: {files:?}"
    );
}

/// With `unsandboxed`, scripts run with the sandbox off; Bash is still allowed only for
/// the interpreters.
#[test]
fn unsandboxed_scripts_turn_the_sandbox_off_and_keep_the_interpreter_rules() {
    let (working_directory, _, mut mode) = script_mode("limited", &[], true);
    mode.unsandboxed = true;
    let (argv, _) = started_with(&working_directory, mode);
    let settings: Value = serde_json::from_str(&flag(&argv, "--settings").unwrap()).unwrap();
    assert_eq!(
        settings,
        json!({
            "sandbox": { "enabled": false },
            "permissions": { "blockReadsOutsideWorkingDirectories": true }
        })
    );
    assert!(
        flag(&argv, "--allowedTools")
            .unwrap()
            .contains("Bash(python3 *)")
    );
}

#[test]
fn the_sandbox_is_found_on_macos_and_on_linux_with_bwrap_and_socat() {
    let bin = std::env::temp_dir().join(format!("ai6-claude-sandbox-{}", std::process::id()));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("bwrap"), "").unwrap();
    let path = Some(std::env::join_paths([&bin]).unwrap());
    let missing = script_sandbox_missing("linux", path.clone()).unwrap();
    assert!(
        missing.contains("socat") && !missing.contains("bwrap and"),
        "{missing}"
    );
    std::fs::write(bin.join("socat"), "").unwrap();
    assert_eq!(script_sandbox_missing("linux", path.clone()), None);
    assert!(script_sandbox_missing("linux", None).is_some());
    assert_eq!(script_sandbox_missing("macos", None), None);
    let windows = script_sandbox_missing("windows", path).unwrap();
    assert!(windows.contains("native Windows"), "{windows}");
    assert!(script_sandbox_missing("freebsd", None).is_some());
    std::fs::remove_dir_all(&bin).unwrap();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let here = handler.assistant_scripts(BTreeMap::new()).unwrap();
    if cfg!(windows) {
        assert!(here.is_some());
    }
}

#[test]
fn an_assistant_may_call_the_built_in_tools_its_mode_offers_and_no_other() {
    let (_, _, scripts) = script_mode("limited", &["docs.python.org"], true);
    let (_, _, denied) = script_mode("denied", &[], false);
    let (_, _, open) = script_mode("open", &[], false);
    for (mode, tool, ends) in [
        (scripts.clone(), "Bash", false),
        (scripts.clone(), "WebFetch", false),
        (scripts, "WebSearch", true),
        (denied.clone(), "Bash", true),
        (denied, "WebFetch", true),
        (open.clone(), "WebSearch", false),
        (open, "PowerShell", true),
    ] {
        let mut input =
            b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}\n".to_vec();
        input.extend_from_slice(
            format!(
                "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\
                     \"id\":\"t\",\"name\":\"{tool}\",\"input\":{{}}}}]}}}}\n"
            )
            .as_bytes(),
        );
        input.extend_from_slice(b"{\"type\":\"result\",\"result\":\"done\"}\n");
        let run = restricted_run(input, restriction(false, Some(&mode)));
        let kinds = std::iter::from_fn(|| run.next_event(400).unwrap())
            .map(|event| event.kind)
            .collect::<Vec<_>>();
        assert_eq!(
            kinds.contains(&"failed".to_owned()),
            ends,
            "{tool} under {:?} with {:?}: {kinds:?}",
            mode.network.policy,
            mode.interpreters
        );
    }
}

#[test]
fn without_a_theater_server_claude_keeps_its_own_tools() {
    let mut argv = vec!["claude".to_owned()];
    add_mcp(&mut argv, &BTreeMap::new());
    assert_eq!(argv, ["claude"]);
}
