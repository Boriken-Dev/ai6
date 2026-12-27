//! The events a Run reports: exits, denied calls, tool names and MCP servers that fail.

use super::*;

/// A terminal that answers `initialize` and then closes its output.
struct EofTerminal;

impl AgentTerminal for EofTerminal {
    fn spawn_private(
        &self,
        value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        self.spawn(value)
    }

    fn spawn(
        &self,
        _value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        Ok(ResumeTerminalRun::new(Vec::new(), Arc::default(), true).into_object())
    }
}

/// A harness that exits while its terminal keeps the output open (ConPTY) ends the Run
/// with one `failed` event naming its exit code and quoting what it wrote last.
#[test]
fn a_harness_that_exits_early_fails_the_run_with_its_status_and_last_output() {
    let terminal = ProcessTerminal::kept_open();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-exit-fixture".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let run = handler
        .start(
            AgentStart {
                mission_id: "mission-exit".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "hello".to_owned(),
                initial_context: Vec::new(),
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                clearance: "field".to_owned(),
                environment: BTreeMap::from([(
                    "CLAUDE_FIXTURE_EXIT".to_owned(),
                    "3".to_owned(),
                )]),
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
            terminal.into_object(),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let failed = loop {
        assert!(Instant::now() < deadline, "the exit was never noticed");
        if let Some(event) = run.next_event(100).unwrap()
            && event.kind == "failed"
        {
            break event;
        }
    };
    let reason = failed.text.unwrap();
    assert!(reason.contains("exited with code 3"), "{reason}");
    assert!(
        reason.contains("Error: the stored login has expired"),
        "{reason}"
    );
    assert_eq!(run.next_event(100).unwrap(), None, "reported once");
    run.close().unwrap();
}

#[test]
fn terminal_eof_emits_one_failed_event_instead_of_polling_forever() {
    let run = open_on(EofTerminal, None);

    let event = run.next_event(2_000).unwrap().unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(run.next_event(100).unwrap(), None);
}

/// Terminal output holding one `result` line, as a resumed Run reads it.
fn result_run(result: Value) -> Object<dyn AgentSession> {
    let mut input = result.to_string().into_bytes();
    input.push(b'\n');
    let terminal = ResumeTerminal {
        spec: Arc::new(Mutex::new(None)),
        input,
        after_clear: "",
        writes: Arc::new(Mutex::new(Vec::new())),
    };
    ClaudeHandler::try_from(ClaudeConfig::default())
        .unwrap()
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-denied".parse().unwrap(),
                run_id: RunId::try_new("claude-run-denied").unwrap(),
                message: None,
                working_directory: "wd".to_owned(),
                environment: BTreeMap::new(),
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
            terminal.into_object(),
        )
        .unwrap()
}

/// The shape Claude Code 2.1.316 writes after a turn whose calls were refused: a success.
#[test]
fn a_denied_call_is_reported_before_the_turn_ends_and_names_only_its_target() {
    let run = result_run(json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": "finished",
        "permission_denials": [
            {"tool_name": "Write", "tool_use_id": "t1", "tool_input": {"content": "secret", "file_path": "/w/a.txt"}},
            {"tool_name": "Bash", "tool_use_id": "t2", "tool_input": {"command": "ls", "description": "secret"}},
            {"tool_name": "Write", "tool_use_id": "t3", "tool_input": {"content": "secret"}},
        ],
    }));
    let events = std::iter::from_fn(|| run.next_event(400).unwrap()).collect::<Vec<_>>();
    let kinds_and_texts = events
        .iter()
        .map(|event| (event.kind.as_str(), event.text.as_deref()))
        .collect::<Vec<_>>();
    assert_eq!(
        kinds_and_texts,
        [
            (DENIED_EVENT, Some("Write, Bash")),
            ("completed", Some("finished")),
        ]
    );
    assert!(events[0].tools.is_empty(), "a refused call did not run");
    let calls: Value = serde_json::from_slice(events[0].data.as_deref().unwrap()).unwrap();
    assert_eq!(
        calls,
        json!([
            {"tool": "Write", "target": "/w/a.txt"},
            {"tool": "Bash", "target": "ls"},
            {"tool": "Write", "target": null},
        ]),
        "only the target of each call, never the rest of its input"
    );
}

#[test]
fn a_turn_with_nothing_denied_reports_only_its_end() {
    for denials in [json!([]), Value::Null] {
        let run = result_run(json!({
            "type": "result",
            "subtype": "success",
            "result": "finished",
            "permission_denials": denials,
        }));
        let kinds = std::iter::from_fn(|| run.next_event(400).unwrap())
            .map(|event| event.kind)
            .collect::<Vec<_>>();
        assert_eq!(kinds, ["completed"]);
    }
}

#[test]
fn an_assistant_message_names_the_tools_it_calls() {
    let value = json!({
        "type": "assistant",
        "message": { "content": [
            { "type": "text", "text": "Fetching the page" },
            { "type": "tool_use", "id": "toolu_1", "name": "WebFetch", "input": {} },
            { "type": "tool_use", "id": "toolu_2", "name": "mcp__ai6-cables__read_cables", "input": {} }
        ] }
    });
    let event = decoded(&value, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "tool");
    assert_eq!(event.text.as_deref(), Some("Fetching the page"));
    assert_eq!(event.tools, ["WebFetch", "mcp__ai6-cables__read_cables"]);
    let plain = json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "hi" }] } });
    let event = decoded(&plain, b"{}".to_vec()).unwrap();
    assert_eq!((event.kind.as_str(), event.tools.len()), ("text", 0));
    // Blocks the Messages API runs itself (platform.claude.com/docs, advisor tool and MCP
    // connector): `server_tool_use`, `mcp_tool_use`. Their results are not calls.
    let server = json!({
        "type": "assistant",
        "message": { "content": [
            { "type": "server_tool_use", "id": "srvtoolu_1", "name": "advisor", "input": {} },
            { "type": "advisor_tool_result", "tool_use_id": "srvtoolu_1", "content": {} },
            { "type": "mcp_tool_use", "id": "mcptoolu_1", "name": "echo", "server_name": "x" }
        ] }
    });
    let event = decoded(&server, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "tool");
    assert_eq!(
        event.tools,
        ["server_tool_use:advisor", "mcp_tool_use:echo"]
    );
}

#[test]
fn a_server_side_tool_call_ends_a_restricted_run() {
    for (block, named) in [
        (
            r#"{"type":"server_tool_use","id":"srvtoolu_1","name":"advisor","input":{}}"#,
            "server_tool_use:advisor",
        ),
        (
            r#"{"type":"mcp_tool_use","id":"mcptoolu_1","name":"board","server_name":"moneypenny"}"#,
            "mcp_tool_use:board",
        ),
        (
            r#"{"type":"web_search_tool_result","tool_use_id":"srvtoolu_1","content":[]}"#,
            "web_search_tool_result",
        ),
        (
            r#"{"type":"code_execution_tool_result","tool_use_id":"srvtoolu_2"}"#,
            "code_execution_tool_result",
        ),
        (
            r#"{"type":"container_upload","file_id":"f"}"#,
            "container_upload",
        ),
        (r#"{"text":"no type"}"#, "untyped"),
    ] {
        let mut input =
            b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}\n".to_vec();
        input.extend_from_slice(
            format!("{{\"type\":\"assistant\",\"message\":{{\"content\":[{block}]}}}}\n")
                .as_bytes(),
        );
        input.extend_from_slice(b"{\"type\":\"result\",\"result\":\"done\"}\n");
        let run = restricted_run(
            input,
            restriction(false, Some(&AssistantMode::moneypenny())),
        );
        let kinds = std::iter::from_fn(|| run.next_event(400).unwrap())
            .map(|event| (event.kind, event.text.unwrap_or_default()))
            .collect::<Vec<_>>();
        assert_eq!(kinds.len(), 2, "{block}: {kinds:?}");
        assert_eq!(kinds[1].0, "failed");
        assert!(kinds[1].1.contains(named), "{}", kinds[1].1);
    }
}

/// Prose, reasoning and an allowed call pass the tripwire.
#[test]
fn expected_blocks_keep_a_restricted_run_going() {
    let message = json!({"type": "assistant", "message": {"content": [
        {"type": "thinking", "thinking": "hm"},
        {"type": "redacted_thinking", "data": "x"},
        {"type": "text", "text": "ok"},
        {"type": "tool_use", "id": "t", "name": "mcp__moneypenny__board", "input": {}},
    ]}});
    assert!(unexpected_blocks(&read_line(&message)).is_empty());
    let run = restricted_run(
        Vec::new(),
        restriction(false, Some(&AssistantMode::moneypenny())),
    );
    let event = decoded(&message, Vec::new()).unwrap();
    assert!(run.shared.tripped(&event, &read_line(&message)).is_none());
}

/// Starts a Run granted `servers` on a Claude Code whose output is `init` (a recorded
/// `system/init` line of 2.1.318, with one server's status as the case needs), and reads its
/// events until it ends or the stream is exhausted.
fn events_after_init(servers: Vec<ai6::LoadoutMcp>, init: &str) -> Vec<AgentEvent> {
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let mut request = start_request("work", None);
    request.loadout = ai6::RunLoadout {
        mcp_servers: servers,
        ..ai6::RunLoadout::default()
    };
    let terminal = HeldTerminal {
        spec: Arc::new(Mutex::new(None)),
        input: init.as_bytes().to_vec(),
        writes: Arc::default(),
        hold: Arc::new(AtomicBool::new(false)),
    };
    let run = handler.start(request, terminal.into_object()).unwrap();
    let mut events = Vec::new();
    while let Some(event) = run.next_event(500).unwrap() {
        let ended = event.kind == "failed";
        events.push(event);
        if ended {
            break;
        }
    }
    events
}

const INIT_SERVER_FAILED: &str = include_str!("../../tests/fixed/init_server_failed.jsonl");

const INIT_SERVER_CONNECTED: &str = include_str!("../../tests/fixed/init_server_connected.jsonl");

#[test]
fn a_failed_mcp_server_in_init_fails_the_start_naming_it() {
    let events = events_after_init(vec![files_server(&[])], INIT_SERVER_FAILED);
    let failed = events
        .iter()
        .find(|event| event.kind == "failed")
        .unwrap_or_else(|| panic!("the Run went on past a failed server: {events:?}"));
    let text = failed.text.as_deref().unwrap_or_default();
    assert!(text.starts_with(ai6::SERVER_MISSING), "{text}");
    assert!(
        text.contains("\"files\"") && text.contains("failed"),
        "{text}"
    );
    // The positive control: the same Run with the server connected goes on.
    let events = events_after_init(vec![files_server(&[])], INIT_SERVER_CONNECTED);
    assert!(
        events.iter().all(|event| event.kind != "failed"),
        "{events:?}"
    );
}

#[test]
fn an_optional_server_that_did_not_attach_is_told_and_the_run_goes_on() {
    let optional = ai6::LoadoutMcp {
        optional: true,
        ..files_server(&[])
    };
    let events = events_after_init(vec![optional], INIT_SERVER_FAILED);
    assert!(
        events.iter().all(|event| event.kind != "failed"),
        "{events:?}"
    );
    let told = events
        .iter()
        .find(|event| event.kind == ai6::SERVER_OPTIONAL_MISSING)
        .unwrap_or_else(|| panic!("the absence was not told: {events:?}"));
    assert!(
        told.text
            .as_deref()
            .unwrap_or_default()
            .contains("\"files\""),
        "{told:?}"
    );
}

#[test]
fn a_granted_server_the_init_does_not_list_is_missing_too() {
    let init = INIT_SERVER_CONNECTED.replace("\"files\"", "\"other\"");
    let events = events_after_init(vec![files_server(&[])], &init);
    let failed = events.iter().find(|event| event.kind == "failed").unwrap();
    assert!(
        failed
            .text
            .as_deref()
            .unwrap_or_default()
            .contains("did not report"),
        "{failed:?}"
    );
}

#[test]
fn an_init_with_no_server_list_leaves_a_granted_server_not_reported() {
    let init = "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}\n";
    let events = events_after_init(vec![files_server(&[])], init);
    let failed = events
        .iter()
        .find(|event| event.kind == "failed")
        .unwrap_or_else(|| panic!("the Run went on with no report: {events:?}"));
    let text = failed.text.as_deref().unwrap_or_default();
    assert!(text.starts_with(ai6::SERVER_MISSING), "{text}");
    assert!(text.contains("did not report"), "{text}");
}
