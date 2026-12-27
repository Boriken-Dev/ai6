//! The events a Run reports: tool calls, text, completion and exits.

use super::*;

/// A tool call that ended `failed` gives the words of its failure, for the turn to quote.
#[test]
fn a_failed_tool_call_item_gives_its_error_and_no_other_item_does() {
    let spawn = "failed to spawn code-mode host /x/codex-code-mode-host: No such file or \
                     directory (os error 2)";
    let failed = read_message(&json!({"method": "item/completed", "params": {"item": {
        "type": "dynamicToolCall", "tool": "exec", "status": "failed",
        "error": {"message": spawn}}}}));
    assert_eq!(
        failed.item().and_then(|item| item.failure()),
        Some(format!("exec: {spawn}"))
    );
    let command = read_message(&json!({"method": "item/completed", "params": {"item": {
        "type": "commandExecution", "status": "failed", "aggregatedOutput": " no such file\n"}}}));
    assert_eq!(
        command.item().and_then(|item| item.failure()).as_deref(),
        Some("no such file")
    );
    let mcp = read_message(&json!({"method": "item/completed", "params": {"item": {
        "type": "mcpToolCall", "server": "ai6-cables", "tool": "send", "status": "failed",
        "error": {"message": "refused"}}}}));
    assert_eq!(
        mcp.item().and_then(|item| item.failure()).as_deref(),
        Some("send: refused")
    );
    for item in [
        json!({"type": "mcpToolCall", "tool": "send", "status": "completed"}),
        json!({"type": "dynamicToolCall", "tool": "exec", "status": "completed"}),
        json!({"type": "agentMessage", "status": "failed", "text": "hi"}),
    ] {
        let message =
            read_message(&json!({"method": "item/completed", "params": {"item": item}}));
        assert_eq!(message.item().and_then(|item| item.failure()), None);
    }
}

/// Opens a thread on `terminal` with the settings of an ungated Mission's.
fn open_on(
    terminal: ScriptedTerminal,
    config: &CodexConfig,
) -> Result<CodexRun, ProviderError> {
    open(Opening {
        config,
        terminal: terminal.into_object(),
        cwd: "/work",
        environment: &BTreeMap::new(),
        mode: Mode {
            config,
            project_settings: true,
            answer_only: false,
            desk: false,
            assistant: None,
            model: None,
            profile: None,
            web: &RunNetwork::default(),
        },
        thread: ThreadStart::New,
        model: None,
        effort: None,
        instructions: None,
        gate: None,
        restriction: None,
        profile: None,
        loadout_overrides: Vec::new(),
        escalation_refused: false,
        home: None,
    })
}

#[test]
fn delta_fixture_maps_to_text_without_losing_provider_data() {
    let message = json!({
        "method": "item/agentMessage/delta",
        "params": { "delta": "hello from Codex" }
    });
    let event = decoded(&message, None).unwrap();
    assert_eq!(event.kind, "text");
    assert_eq!(event.text.as_deref(), Some("hello from Codex"));
    assert_eq!(
        serde_json::from_slice::<Value>(event.data.as_deref().unwrap()).unwrap(),
        message
    );
}

#[test]
fn turn_completed_fixture_maps_to_completed() {
    let event = decoded(&json!({ "method": "turn/completed", "params": {} }), None).unwrap();
    assert_eq!(event.kind, "completed");
}

#[test]
fn terminal_eof_is_a_provider_failure_not_an_idle_timeout() {
    let config = CodexConfig::default();
    let terminal = ScriptedTerminal::new(Vec::new(), 1).ending(Ending::Eof);
    let error = open_on(terminal, &config)
        .err()
        .expect("an app server with no output is not a thread")
        .to_string();

    assert!(error.contains("closed its terminal"), "{error}");
}

#[test]
fn an_app_server_that_exits_fails_the_run_with_its_status_and_last_output() {
    // Behind a terminal that keeps its output open (ConPTY): it exits after its thread opened.
    let terminal = ScriptedTerminal::new(
        vec![
            b"{\"id\":1,\"result\":{}}\n".to_vec(),
            b"{\"id\":2,\"result\":{\"thread\":{\"id\":\"t\"}}}\nerror: unknown model \"nope\"\r\n"
                .to_vec(),
        ],
        2,
    )
    .ending(Ending::Exited(2));
    let config = CodexConfig::default();
    let run = open_on(terminal, &config).unwrap();
    let output = run.next_event(2_000).unwrap().unwrap();
    assert_eq!(output.kind, "output");
    let failed = run.next_event(2_000).unwrap().unwrap();
    assert_eq!(failed.kind, "failed");
    let reason = failed.text.unwrap();
    assert!(reason.contains("exited with code 2"), "{reason}");
    assert!(reason.contains("unknown model"), "{reason}");
    assert_eq!(run.next_event(100).unwrap(), None, "reported once");

    // And one that exits before its thread opened is why the start failed.
    let terminal =
        ScriptedTerminal::new(vec![b"error: unknown model \"nope\"\r\n".to_vec()], 1)
            .ending(Ending::Exited(2));
    let error = open_on(terminal, &config)
        .err()
        .expect("no thread opened")
        .to_string();
    assert!(error.contains("exited with code 2"), "{error}");
    assert!(error.contains("unknown model"), "{error}");
}

#[test]
fn the_configured_tail_bounds_what_a_failed_run_quotes() {
    let config = CodexConfig {
        tail_lines: 2,
        tail_line_bytes: 4,
        ..CodexConfig::default()
    };
    let terminal =
        ScriptedTerminal::new(vec![b"one one\r\ntwo two\r\nthree three\r\n".to_vec()], 1)
            .ending(Ending::Exited(1));
    let reason = open_on(terminal, &config)
        .err()
        .expect("no thread opened")
        .to_string();
    let reason = reason.trim_end_matches(" (GUATIAO_ERR_INTERNAL)");
    assert!(reason.ends_with("its last output:\ntwo \nthre"), "{reason}");
}

#[test]
fn the_configured_size_bounds_an_assistants_context_file() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("context.md");
    std::fs::write(&file, "twelve bytes").unwrap();
    let mut mode = AssistantMode::moneypenny();
    mode.context_file = Some(file.to_string_lossy().into_owned());

    let error = assistant_instructions(&mode, Scripts::None, 11).unwrap_err();
    assert!(error.to_string().contains("more than 11"), "{error}");
    let told = assistant_instructions(&mode, Scripts::None, 12).unwrap();
    assert!(told.iter().any(|part| part == "twelve bytes"), "{told:?}");
}

#[test]
fn a_started_web_search_or_tool_call_names_its_tool() {
    let search = json!({
        "method": "item/started",
        "params": { "item": { "type": "webSearch", "id": "i1", "query": "rust" } }
    });
    assert_eq!(decoded(&search, None).unwrap().tools, ["WebSearch"]);
    let call = json!({
        "method": "item/started",
        "params": { "item": { "type": "mcpToolCall", "server": "docs", "tool": "fetch_page" } }
    });
    assert_eq!(decoded(&call, None).unwrap().tools, ["fetch_page"]);
    let command = json!({
        "method": "item/started",
        "params": { "item": { "type": "commandExecution", "command": "ls" } }
    });
    assert!(decoded(&command, None).unwrap().tools.is_empty());
}

/// Codex 0.177.4 records a nested MCP call as an `mcpToolCall` item, started and completed, and
/// says no `mcp_tool_call_end`: the call is counted from the item, its failure is read from the
/// completed item, and the older event name, if a Codex still sent it, is neither counted nor
/// needed.
#[test]
fn a_nested_mcp_call_is_counted_from_its_items_and_no_end_event_is_needed() {
    let item = |method: &str, status: &str| {
        json!({"method": method, "params": {"item": {
            "type": "mcpToolCall", "server": "ai6-cables", "tool": "send", "status": status,
            "error": {"message": "refused"}}}})
    };
    assert_eq!(
        decoded(&item("item/started", "inProgress"), None)
            .unwrap()
            .tools,
        ["send"]
    );
    let completed = read_message(&item("item/completed", "failed"));
    assert_eq!(
        completed.item().and_then(|item| item.failure()).as_deref(),
        Some("send: refused")
    );
    let old =
        json!({"method": "mcp_tool_call_end", "params": {"call_id": "c1", "tool": "send"}});
    assert!(decoded(&old, None).is_none_or(|decoded| decoded.tools.is_empty()));
    assert_eq!(
        read_message(&old).item().and_then(|item| item.failure()),
        None
    );
}
