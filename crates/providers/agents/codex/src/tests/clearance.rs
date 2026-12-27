//! What a thread may do at each clearance and placement.

use super::*;

/// What a `desk` run working in `directory`, without a gate, answers to `stream`.
fn answered_at_desk(directory: &Path, stream: &str) -> Value {
    let (run, writes) = scripted_run(
        stream.as_bytes(),
        &directory.to_string_lossy(),
        None,
        restriction(false, None, Some(&BTreeMap::new()), false),
    );
    let _ = events_until_quiet(&run);
    written_decision(&writes)
        .expect("the file change was answered, not left waiting")
        .0
}

#[test]
fn this_handler_can_hold_a_thread_to_its_plan() {
    let handler = CodexHandler::try_from(CodexConfig::default()).unwrap();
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
fn a_desk_thread_without_a_gate_may_change_files_only_inside_its_directory() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let path = |path: &Path| path.to_string_lossy().into_owned();
    assert_eq!(
        answered_at_desk(&work, &file_change(&path(&work.join("p.md")), Value::Null)),
        "accept"
    );
    for (why, stream) in [
        (
            "outside",
            file_change(&path(&root.path().join("outside.md")), Value::Null),
        ),
        (
            "climbing out",
            file_change(&format!("{}/../outside.md", path(&work)), Value::Null),
        ),
        (
            "a wider root",
            file_change(&path(&work.join("p.md")), json!(path(root.path()))),
        ),
    ] {
        assert_eq!(answered_at_desk(&work, &stream), "decline", "{why}");
    }
}

/// The settings a start, then a resume, at `clearance` hand the app server, and the policy each
/// thread was started with.
fn launched_at(
    clearance: &str,
    executable: &str,
    environment: BTreeMap<String, String>,
) -> Launched {
    let mut environment = environment;
    environment.insert(
        "CODEX_FIXTURE_THREAD_ID".to_owned(),
        "codex-clearance-thread".to_owned(),
    );
    environment.insert("CODEX_FIXTURE_SHOW_POLICY".to_owned(), "1".to_owned());
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: executable.to_owned(),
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
                mission_id: "mission-clearance".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "work".to_owned(),
                initial_context: Vec::new(),
                working_directory: cwd.clone(),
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
    let first = read_to_completion(&started);
    started.close().unwrap();
    let resumed = handler
        .resume(
            AgentResume {
                mission_id: "mission-clearance".parse().unwrap(),
                run_id: RunId::try_new("codex-clearance-thread").unwrap(),
                message: Some("more".to_owned()),
                working_directory: cwd,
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
    let second = read_to_completion(&resumed);
    resumed.close().unwrap();
    let policy = |events: &[AgentEvent]| -> Value {
        let text = events
            .iter()
            .find_map(|event| event.text.as_deref()?.strip_prefix("policy: "))
            .expect("the thread's policy was reported");
        serde_json::from_str(text).unwrap()
    };
    let policies = [policy(&first), policy(&second)];
    let specs = terminal.specs.lock().unwrap();
    let servers: Vec<_> = specs
        .iter()
        .filter(|spec| spec.argv[1] == "app-server")
        .map(|spec| spec.argv[2..].to_vec())
        .collect();
    let rendered = specs
        .iter()
        .filter(|spec| spec.argv.len() > 2 && spec.argv[1..3] == ["debug", "prompt-input"])
        .count();
    assert_eq!(servers.len(), 2);
    Launched {
        servers,
        policies,
        rendered,
    }
}

struct Launched {
    servers: Vec<Vec<String>>,
    policies: [Value; 2],
    /// How many times `codex debug prompt-input` ran.
    rendered: usize,
}

#[test]
fn a_threads_settings_follow_its_clearance_on_start_and_resume() {
    let station = [
        "mcp_servers.ai6-cables.url=\"http://127.0.0.1:1/mcp\"",
        "mcp_servers.ai6-cables.bearer_token_env_var=\"AI6_CABLE_MCP_TOKEN\"",
        "mcp_servers.ai6-cables.default_tools_approval_mode=\"approve\"",
        "web_search=\"disabled\"",
    ];
    // A field thread keeps its shell and loses the other built-in tools.
    let field: Vec<&str> = station
        .iter()
        .copied()
        .chain(NO_BUILT_IN_TOOLS.into_iter().filter(|setting| {
            !setting.starts_with("web_search=") && !setting.starts_with("features.shell_tool=")
        }))
        .collect();
    for (index, clearance) in ["field", "00"].iter().enumerate() {
        let launched = launched_at(
            clearance,
            &format!("codex-field-clearance-fixture-{index}"),
            cable(),
        );
        assert_eq!(launched.rendered, 0, "{clearance}: no tool check");
        for server in &launched.servers {
            assert_eq!(settings(server), field, "{clearance}");
        }
        for policy in &launched.policies {
            assert_eq!(policy["sandbox"], Value::Null, "{clearance}");
            assert_eq!(policy["approvalPolicy"], "untrusted", "{clearance}");
        }
    }
    // A value the handler does not know, an empty one included, gets the least it can give.
    // The fake lists `code_mode_host`, kept, and `tool_suggest`, switched off.
    let desk: Vec<&str> = station
        .iter()
        .copied()
        .chain(
            NO_BUILT_IN_TOOLS
                .into_iter()
                .filter(|setting| !setting.starts_with("web_search=")),
        )
        .chain(["features.tool_suggest=false"])
        .collect();
    for (index, clearance) in ["desk", "developer", ""].iter().enumerate() {
        let launched = launched_at(
            clearance,
            &format!("codex-desk-clearance-fixture-{index}"),
            cable(),
        );
        assert_eq!(launched.rendered, 2, "{clearance:?}: checked each time");
        for server in &launched.servers {
            assert_eq!(settings(server), desk, "{clearance:?}");
        }
        for policy in &launched.policies {
            assert_eq!(policy["sandbox"], "read-only", "{clearance:?}");
            assert_eq!(policy["approvalPolicy"], "untrusted", "{clearance:?}");
        }
    }
}

#[test]
fn the_theater_server_waits_as_long_as_the_station_says_a_call_may_take() {
    let mut environment = cable();
    environment.extend([
        (
            "AI6_THEATER_MCP_URL".to_owned(),
            "http://127.0.0.1:2/mcp".to_owned(),
        ),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "token".to_owned()),
    ]);
    let without = app_server_argv("codex", &environment, &RunNetwork::default());
    assert!(
        !without
            .iter()
            .any(|argument| argument.contains("tool_timeout_sec")),
        "no timeout named, none set"
    );
    environment.insert(
        "AI6_THEATER_MCP_TIMEOUT_MS".to_owned(),
        "3630001".to_owned(),
    );
    let argv = app_server_argv("codex", &environment, &RunNetwork::default());
    let timeouts: Vec<&String> = argv
        .iter()
        .filter(|argument| argument.contains("tool_timeout_sec"))
        .collect();
    assert_eq!(timeouts, ["mcp_servers.ai6-theater.tool_timeout_sec=3631"]);
    let cables_only = app_server_argv("codex", &cable(), &RunNetwork::default());
    assert!(
        !cables_only
            .iter()
            .any(|argument| argument.contains("tool_timeout_sec"))
    );
}

/// A Mission's thread at `field` keeps its shell and has none of the other built-in tools,
/// whatever its web policy says of `web_search`, which is set once.
#[test]
fn a_field_thread_keeps_its_shell_and_none_of_the_built_in_tools_a_headless_run_cannot_use() {
    for web in [RunNetwork::default(), web_of("open", &[])] {
        let argv = field_argv("codex", &cable(), &web);
        let settings: Vec<&str> = argv
            .windows(2)
            .filter(|pair| pair[0] == "-c")
            .map(|pair| pair[1].as_str())
            .collect();
        for off in NO_BUILT_IN_TOOLS {
            if off.starts_with("features.shell_tool=") {
                assert!(!settings.contains(&off), "{off}: {settings:?}");
            } else if !off.starts_with("web_search=") {
                assert!(settings.contains(&off), "{off}: {settings:?}");
            }
        }
        assert_eq!(
            settings
                .iter()
                .filter(|setting| setting.starts_with("web_search="))
                .count(),
            1,
            "{settings:?}"
        );
        assert!(
            settings
                .contains(&"mcp_servers.ai6-cables.default_tools_approval_mode=\"approve\"")
        );
    }
    // A desk thread is the field's servers and web setting, then every built-in tool off.
    let desk = desk_argv("codex", &cable());
    assert!(desk.contains(&"features.shell_tool=false".to_owned()));
}

#[test]
fn a_native_theater_is_codexs_own_environment_and_keeps_its_shell_tool() {
    let mut environment = BTreeMap::from([
        (
            "AI6_THEATER_MCP_URL".to_owned(),
            "http://127.0.0.1:2/mcp".to_owned(),
        ),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "theater".to_owned()),
    ]);
    assert!(native_environment(&environment).is_none());
    assert!(
        app_server_argv("codex", &environment, &RunNetwork::default())
            .contains(&"features.shell_tool=false".to_owned()),
        "the tools way turns the shell off"
    );
    environment.extend([
        ("AI6_THEATER_EXEC_ID".to_owned(), "theater".to_owned()),
        (
            "AI6_THEATER_EXEC_URL".to_owned(),
            "ws://127.0.0.1:9".to_owned(),
        ),
        ("AI6_THEATER_EXEC_TOKEN".to_owned(), "bearer".to_owned()),
        ("AI6_THEATER_EXEC_CWD".to_owned(), "/work".to_owned()),
    ]);
    let native = native_environment(&environment).expect("a native environment");
    assert_eq!(
        (native.id.as_str(), native.url.as_str(), native.cwd.as_str()),
        ("theater", "ws://127.0.0.1:9", "/work")
    );
    assert!(
        !app_server_argv("codex", &environment, &RunNetwork::default())
            .contains(&"features.shell_tool=false".to_owned()),
        "its shell runs in the Theater"
    );
}

#[test]
fn a_desk_thread_on_a_remote_theater_has_no_tool_that_runs_or_writes() {
    let mut environment = cable();
    environment.extend([
        (
            "AI6_THEATER_MCP_URL".to_owned(),
            "http://127.0.0.1:2/mcp".to_owned(),
        ),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "token".to_owned()),
    ]);
    let launched = launched_at("desk", "codex-desk-remote-fixture", environment.clone());
    for server in &launched.servers {
        assert!(settings(server).contains(&THEATER_TOOLS_OFF), "{server:?}");
    }
    for policy in &launched.policies {
        assert_eq!(policy["sandbox"], "read-only");
        assert_eq!(
            policy["approvalPolicy"], "never",
            "nothing lands on the Station"
        );
    }
    let launched = launched_at("field", "codex-field-remote-fixture", environment);
    for server in &launched.servers {
        assert!(!settings(server).contains(&THEATER_TOOLS_OFF), "{server:?}");
    }
}

/// `codex debug prompt-input` of Codex 0.164.0 for a `desk` thread. `SCRIPTS_PROMPT` stands for
/// a thread whose `exec` still nests the command tools.
const DESK_PROMPT: &str =
    include_str!("../../tests/fixtures/codex-0.164.0/prompt-input-desk.json");

fn desk_start(
    executable: &str,
    prompt: &str,
    extra: &[(&str, &str)],
) -> Result<Object<dyn AgentSession>, ProviderError> {
    desk_start_on(ProcessTerminal::new(), executable, prompt, extra)
}

fn desk_start_on(
    terminal: ProcessTerminal,
    executable: &str,
    prompt: &str,
    extra: &[(&str, &str)],
) -> Result<Object<dyn AgentSession>, ProviderError> {
    let mut environment = cable();
    environment.insert(
        "CODEX_FIXTURE_THREAD_ID".to_owned(),
        "codex-desk-thread".to_owned(),
    );
    environment.extend(
        extra
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
    );
    CodexHandler::try_from(CodexConfig {
        executable: executable.to_owned(),
        ..CodexConfig::default()
    })
    .unwrap()
    .start(
        AgentStart {
            mission_id: "mission-desk".parse().unwrap(),
            agent_id: "007".to_owned(),
            prompt: prompt.to_owned(),
            initial_context: Vec::new(),
            working_directory: std::env::current_dir()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            clearance: "desk".to_owned(),
            environment,
            model: Some("gpt-6.1-sol".to_owned()),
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
        terminal.into_object(),
    )
}

/// `codex mcp list --json` prints each server's environment values: only the app server, the
/// Run itself, may run where its viewers read it.
#[test]
fn the_tool_check_runs_out_of_the_viewers_sight_and_the_app_server_in_it() {
    let terminal = ProcessTerminal::new();
    let desk = DESK_PROMPT.replace('\n', "");
    let run = desk_start_on(
        terminal.clone(),
        "codex-private-probe-fixture",
        "work",
        &[("CODEX_FIXTURE_PROMPT_INPUT", &desk)],
    )
    .unwrap();
    read_to_completion(&run);
    run.close().unwrap();
    let private = terminal.private.lock().unwrap();
    for command in ["--version", "features", "mcp", "debug"] {
        assert!(private.iter().any(|word| word == command), "{private:?}");
    }
    assert!(
        !private.iter().any(|word| word == "app-server"),
        "{private:?}"
    );
    assert!(
        terminal
            .specs
            .lock()
            .unwrap()
            .iter()
            .any(|spec| spec.argv[1] == "app-server")
    );
}

#[test]
fn a_desk_thread_starts_only_if_codex_gives_it_no_command_tool() {
    let desk = DESK_PROMPT.replace('\n', "");
    let run = desk_start(
        "codex-desk-offered-fixture",
        "work",
        &[("CODEX_FIXTURE_PROMPT_INPUT", &desk)],
    )
    .unwrap();
    let events = read_to_completion(&run);
    assert!(
        !events.iter().any(|event| event.kind == "weakened"),
        "{events:?}"
    );
    run.close().unwrap();

    let nests_commands = SCRIPTS_PROMPT.replace('\n', "");
    let refused = match desk_start(
        "codex-desk-commands-fixture",
        "work",
        &[("CODEX_FIXTURE_PROMPT_INPUT", &nests_commands)],
    ) {
        Ok(_) => panic!("a desk thread with exec_command started"),
        Err(error) => error.to_string(),
    };
    assert!(
        refused.contains("exec_command") && refused.contains(TOOL_CHECK_ENV),
        "{refused}"
    );
    let run = desk_start(
        "codex-desk-commands-warned-fixture",
        "work",
        &[
            ("CODEX_FIXTURE_PROMPT_INPUT", &nests_commands),
            (TOOL_CHECK_ENV, "warn"),
        ],
    )
    .unwrap();
    let events = read_to_completion(&run);
    assert!(
        events.iter().any(|event| event.kind == "weakened"
            && event.text.as_deref().unwrap().contains("exec_command")),
        "{events:?}"
    );
    run.close().unwrap();
}

#[test]
fn a_desk_thread_is_told_it_has_no_tool_that_reads_the_checkout() {
    let desk = DESK_PROMPT.replace('\n', "");
    let run = desk_start(
        "codex-desk-told-fixture",
        "work",
        &[
            ("CODEX_FIXTURE_PROMPT_INPUT", &desk),
            ("CODEX_FIXTURE_SHOW_POLICY", "1"),
        ],
    )
    .unwrap();
    let events = read_to_completion(&run);
    let told = reported_policy(&events)["developerInstructions"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(told.contains("no tool that reads a file"), "{told:?}");
    run.close().unwrap();
}

#[test]
fn a_desk_thread_that_runs_a_command_anyway_is_ended() {
    for (executable, prompt) in [
        ("codex-desk-item-fixture", "item: commandExecution"),
        ("codex-desk-ask-fixture", "run: rm -rf /"),
    ] {
        let run = desk_start(executable, prompt, &[]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        let reason = loop {
            assert!(Instant::now() < deadline, "{prompt}: never ended");
            if let Some(event) = run.next_event(100).unwrap()
                && event.kind == "failed"
            {
                break event.text.unwrap();
            }
        };
        assert!(reason.contains("restricted Codex thread used"), "{reason}");
        run.close().unwrap();
    }
}

#[test]
fn remote_hands_adds_the_theater_server_and_a_read_only_sandbox() {
    let environment = std::collections::BTreeMap::from([
        (
            "AI6_THEATER_MCP_URL".to_owned(),
            "http://127.0.0.1:43211/mcp".to_owned(),
        ),
        (
            "AI6_THEATER_MCP_TOKEN".to_owned(),
            "theater-secret-token".to_owned(),
        ),
    ]);
    assert!(is_remote_hands(&environment));
    assert!(!is_remote_hands(&std::collections::BTreeMap::new()));

    let argv = app_server_argv("codex", &environment, &RunNetwork::default());
    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.ai6-theater.url=\"http://127.0.0.1:43211/mcp\""
    }));
    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.ai6-theater.bearer_token_env_var=\"AI6_THEATER_MCP_TOKEN\""
    }));
    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.ai6-theater.default_tools_approval_mode=\"approve\""
    }));
    assert!(
        argv.iter()
            .all(|argument| !argument.contains("theater-secret-token"))
    );

    assert!(
        argv.iter()
            .any(|argument| argument == "features.shell_tool=false"),
        "on Linux its read-only sandbox lets a command read any file of the Station: {argv:?}"
    );
    assert!(
        !app_server_argv(
            "codex",
            &std::collections::BTreeMap::new(),
            &RunNetwork::default()
        )
        .iter()
        .any(|argument| argument == "features.shell_tool=false"),
        "a field Run on the Station keeps its commands"
    );

    let mut params = ThreadPolicy::default();
    restrict_to_remote_hands(&mut params);
    assert_eq!(params.sandbox, Some("read-only"));
    assert_eq!(params.approval_policy, Some("never"));
}

/// Codex reads `projects.<path>.trust_level` (`trusted` or `untrusted`), and an untrusted
/// project skips its `.codex/` layer: config, hooks and rules (Codex config reference).
#[test]
fn an_ignored_project_is_marked_untrusted_in_one_inline_table() {
    let [flag, value] = untrusted_project("C:\\safe houses\\m.1");
    assert_eq!(flag, "-c");
    let (key, table) = value.split_once('=').unwrap();
    assert_eq!(key, "projects", "no dotted key for a path that holds dots");
    let parsed: toml::Table = toml::from_str(&format!("projects = {table}")).unwrap();
    assert_eq!(
        parsed["projects"]["C:\\safe houses\\m.1"]["trust_level"].as_str(),
        Some("untrusted")
    );
}
