//! Starting, resuming, compacting and clearing a thread, and the Runs another handler wrote.

use super::*;

#[test]
fn a_threads_rollout_is_found_under_codex_home() {
    let home = tempfile::tempdir().unwrap();
    let day = home
        .path()
        .join("sessions")
        .join("2026")
        .join("11")
        .join("04");
    std::fs::create_dir_all(&day).unwrap();
    let file = day.join("rollout-2026-11-04T10-00-00-0195-thread.jsonl");
    std::fs::write(&file, "{}\n").unwrap();
    let query = |thread: &str| RunRecordQuery {
        run_id: thread.to_owned(),
        working_directory: "/work".to_owned(),
        environment: BTreeMap::from([(
            "CODEX_HOME".to_owned(),
            home.path().to_string_lossy().into_owned(),
        )]),
    };
    let found = codex_record(&query("0195-thread")).unwrap();
    assert_eq!(std::path::PathBuf::from(found.path), file);
    assert_eq!(found.format, RECORD_FORMAT);
    assert!(codex_record(&query("other")).is_none());
    assert!(codex_record(&query("../0195-thread")).is_none());
}

#[test]
fn process_run_restarts_and_resumes_with_the_same_provider_thread() {
    let terminal = ProcessTerminal::new();
    let run_id = RunId::try_new("codex-process-thread-42").unwrap();
    let environment = BTreeMap::from([("CODEX_FIXTURE_THREAD_ID".to_owned(), run_id.to_string())]);
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-process-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();

    let started = handler
        .start(
            AgentStart {
                mission_id: "mission-process-42".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "first process turn".to_owned(),
                initial_context: vec!["context before the prompt".to_owned()],
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                clearance: "field".to_owned(),
                environment: environment.clone(),
                model: Some("gpt-5".to_owned()),
                effort: Some("high".to_owned()),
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
    let first_events = read_to_completion(&started);
    assert_eq!(started.session_id().unwrap(), Some(run_id.to_string()));
    assert!(first_events.iter().any(|event| {
        event.kind == "text" && event.text.as_deref() == Some("first process turn")
    }));
    assert!(first_events.iter().any(|event| event.kind == "completed"));
    started.close().unwrap();

    let resumed = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-process-42".parse().unwrap(),
                run_id: run_id.clone(),
                message: Some("resumed process turn".to_owned()),
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                environment,
                model: Some("gpt-5".to_owned()),
                effort: Some("high".to_owned()),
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
    assert_eq!(resumed.session_id().unwrap(), Some(run_id.to_string()));
    let resumed_events = read_to_completion(&resumed);
    assert!(resumed_events.iter().any(|event| {
        event.kind == "text" && event.text.as_deref() == Some("resumed process turn")
    }));
    assert!(resumed_events.iter().any(|event| event.kind == "completed"));
    resumed.close().unwrap();

    let specs = terminal.specs.lock().unwrap();
    assert_eq!(specs.len(), 2);
    let cwd = std::env::current_dir().unwrap();
    let expected = [
        vec![
            "codex-process-fixture".to_owned(),
            "app-server".to_owned(),
            "-c".to_owned(),
            "web_search=\"disabled\"".to_owned(),
        ],
        no_built_in_tools_but_web(true),
        untrusted_project(&cwd.to_string_lossy()).to_vec(),
    ]
    .concat();
    assert_eq!(
        specs[0].argv, expected,
        "start ignores the project's settings"
    );
    assert_eq!(specs[1].argv, expected, "and so does resume");
}

/// The Theater's environment `native_environment` reads, as the Station serves one.
fn theater_environment() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("AI6_THEATER_EXEC_ID".to_owned(), "theater".to_owned()),
        (
            "AI6_THEATER_EXEC_URL".to_owned(),
            "ws://127.0.0.1:9".to_owned(),
        ),
        ("AI6_THEATER_EXEC_TOKEN".to_owned(), "bearer".to_owned()),
        ("AI6_THEATER_EXEC_CWD".to_owned(), "/work".to_owned()),
    ])
}

#[test]
fn a_thread_in_a_theaters_environment_is_never_resumed_onto_the_station() {
    let terminal = ScriptedTerminal::new(Vec::new(), 0);
    let spec = terminal.spec.clone();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-test".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let Err(refused) = handler.resume(
        AgentResume {
            clearance: "field".to_owned(),
            mission_id: "mission-42".parse().unwrap(),
            run_id: RunId::try_new("codex-thread-42").unwrap(),
            message: Some("continue".to_owned()),
            working_directory: "/work".to_owned(),
            environment: theater_environment(),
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
    ) else {
        panic!("a resumed thread would run its commands on the Station");
    };
    assert!(refused.to_string().contains("on the Station"), "{refused}");
    assert!(
        spec.lock().unwrap().is_none(),
        "the app server was never started"
    );
    // A thread with no environment of its own (a desk or answer-only thread) is no such risk.
    assert!(refuse_resume_in_theater(&theater_environment(), true).is_ok());
    assert!(refuse_resume_in_theater(&BTreeMap::new(), false).is_ok());
}

#[test]
fn resume_reattaches_and_submits_a_turn_to_the_same_provider_thread() {
    let run_id = RunId::try_new("codex-thread-42").unwrap();
    let terminal = ScriptedTerminal::new(
        vec![
            b"{\"id\":1,\"result\":{}}\n".to_vec(),
            b"{\"id\":2,\"result\":{\"thread\":{\"id\":\"codex-thread-42\"}}}\n".to_vec(),
            b"{\"id\":3,\"result\":{\"data\":[]}}\n".to_vec(),
            b"{\"id\":4,\"result\":{\"turn\":{\"id\":\"turn-1\"}}}\n".to_vec(),
        ],
        4,
    );
    let (spec, writes, killed) = (
        terminal.spec.clone(),
        terminal.writes.clone(),
        terminal.killed.clone(),
    );
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-test".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let run = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-42".parse().unwrap(),
                run_id: run_id.clone(),
                message: Some("continue the same Run".to_owned()),
                working_directory: "C:\\station\\mission-42".to_owned(),
                environment: BTreeMap::from([("TOKEN".to_owned(), "fresh".to_owned())]),
                model: Some("gpt-5".to_owned()),
                effort: Some("high".to_owned()),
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
        .unwrap();

    assert_eq!(run.session_id().unwrap(), Some(run_id.to_string()));

    let spec = spec.lock().unwrap().clone().unwrap();
    assert_eq!(
        spec.argv,
        [
            vec![
                "codex-test".to_owned(),
                "app-server".to_owned(),
                "-c".to_owned(),
                "web_search=\"disabled\"".to_owned(),
            ],
            no_built_in_tools_but_web(true),
            untrusted_project("C:\\station\\mission-42").to_vec(),
        ]
        .concat()
    );
    assert_eq!(spec.cwd.as_deref(), Some("C:\\station\\mission-42"));
    assert_eq!(
        spec.env.as_ref().unwrap().get("TOKEN").map(String::as_str),
        Some("fresh")
    );

    let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
    let messages = written
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(messages[0]["method"], "initialize");
    assert_eq!(messages[1]["method"], "initialized");
    assert_eq!(messages[2]["method"], "thread/resume");
    assert_eq!(messages[2]["params"]["threadId"], "codex-thread-42");
    assert_eq!(messages[2]["params"]["excludeTurns"], true);
    assert_eq!(messages[2]["params"]["model"], "gpt-5");
    assert_eq!(messages[2]["params"]["cwd"], "C:\\station\\mission-42");
    assert_eq!(messages[3]["method"], "skills/list");
    assert_eq!(messages[4]["method"], "turn/start");
    assert_eq!(messages[4]["params"]["threadId"], "codex-thread-42");
    assert_eq!(messages[4]["params"]["effort"], "high");
    assert_eq!(
        messages[4]["params"]["input"][0]["text"],
        "continue the same Run"
    );
    assert!(!killed.load(Ordering::Acquire));
}

/// A resumed Run whose app server answers the requests in order with `answers`.
fn resumed_with(
    answers: Vec<Vec<u8>>,
    expected: usize,
) -> (Object<dyn AgentSession>, Arc<Mutex<Vec<u8>>>) {
    let terminal = ScriptedTerminal::new(answers, expected);
    let writes = terminal.writes.clone();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-test".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let run = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-42".parse().unwrap(),
                run_id: RunId::try_new("codex-thread-42").unwrap(),
                message: None,
                working_directory: "C:\\station\\mission-42".to_owned(),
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
        .unwrap();
    (run, writes)
}

fn lines_of(messages: &[Value]) -> Vec<u8> {
    let mut out = Vec::new();
    for message in messages {
        out.extend_from_slice(message.to_string().as_bytes());
        out.push(b'\n');
    }
    out
}

/// `thread/compact/start` answers `{}` at once and the compaction is a turn of its own with
/// one `contextCompaction` item; Codex 0.166.0 counts the thread's context again before the
/// item completes (the lines are what it wrote, cut to what the handler reads).
#[test]
fn a_compaction_asks_the_thread_and_counts_the_tokens_before_and_after() {
    let answer = [
        json!({"id": 4, "result": {}}),
        json!({"method": "turn/started", "params": {"threadId": "codex-thread-42", "turn": {"id": "turn-c"}}}),
        usage(28857),
        json!({"method": "item/started", "params": {"item": {"type": "contextCompaction", "id": "c1"}}}),
        usage(34965),
        usage(14185),
        json!({"method": "item/completed", "params": {"item": {"type": "contextCompaction", "id": "c1"}}}),
        json!({"method": "turn/completed", "params": {"turn": {"id": "turn-c", "status": "completed"}}}),
    ];
    let (run, writes) = resumed_with(
        vec![
            b"{\"id\":1,\"result\":{}}\n".to_vec(),
            b"{\"id\":2,\"result\":{\"thread\":{\"id\":\"codex-thread-42\"}}}\n".to_vec(),
            b"{\"id\":3,\"result\":{\"data\":[]}}\n".to_vec(),
            lines_of(&answer),
        ],
        4,
    );
    run.send_message(AgentMessage {
        text: SessionCommand::Compact {
            focus: Some("ignored: the request takes none".to_owned()),
        }
        .encode(),
    })
    .unwrap();
    let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
    let request = written
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|message| message["method"] == "thread/compact/start")
        .expect("the compaction is asked of the thread");
    assert_eq!(request["params"], json!({"threadId": "codex-thread-42"}));

    let events = std::iter::from_fn(|| run.next_event(400).unwrap()).collect::<Vec<_>>();
    let compacted = events
        .iter()
        .find(|event| event.kind == ai6::COMPACTED_EVENT)
        .expect("the compaction is an event");
    let change = SessionChange::of(compacted).unwrap();
    assert_eq!(change.trigger.as_deref(), Some("manual"));
    assert_eq!(
        (change.tokens_before, change.tokens_after),
        (Some(28857), Some(14185))
    );
    let kinds = events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>();
    let at = |kind: &str| kinds.iter().position(|k| *k == kind).unwrap();
    assert!(at("item/completed") < at(ai6::COMPACTED_EVENT));
    assert!(at(ai6::COMPACTED_EVENT) < at("completed"));
}

/// A turn the Station asked to compact that ends with no compaction says why, before it ends.
#[test]
fn a_compaction_turn_that_does_not_compact_is_reported_before_it_ends() {
    let answer = [
        json!({"id": 4, "result": {}}),
        json!({"method": "turn/completed", "params": {"turn": {"id": "turn-c", "status": "failed",
            "error": {"message": "context compaction failed"}}}}),
    ];
    let (run, _writes) = resumed_with(
        vec![
            b"{\"id\":1,\"result\":{}}\n".to_vec(),
            b"{\"id\":2,\"result\":{\"thread\":{\"id\":\"codex-thread-42\"}}}\n".to_vec(),
            b"{\"id\":3,\"result\":{\"data\":[]}}\n".to_vec(),
            lines_of(&answer),
        ],
        4,
    );
    run.send_message(AgentMessage {
        text: SessionCommand::Compact { focus: None }.encode(),
    })
    .unwrap();
    let events = std::iter::from_fn(|| run.next_event(400).unwrap()).collect::<Vec<_>>();
    let kinds = events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>();
    assert_eq!(kinds.first().copied(), Some(ai6::COMPACT_FAILED_EVENT));
    assert_eq!(events[0].text.as_deref(), Some("context compaction failed"));
    assert!(!kinds.contains(&ai6::COMPACTED_EVENT));
}

/// A clear is `thread/start` on the same app server: the Run takes the new thread, which the
/// next message is a turn of, and the old thread's token count is forgotten.
#[test]
fn a_clear_opens_another_thread_on_the_same_app_server() {
    let (run, writes) = resumed_with(
        vec![
            b"{\"id\":1,\"result\":{}}\n".to_vec(),
            b"{\"id\":2,\"result\":{\"thread\":{\"id\":\"codex-thread-42\"}}}\n".to_vec(),
            b"{\"id\":3,\"result\":{\"data\":[]}}\n".to_vec(),
            b"{\"id\":4,\"result\":{\"thread\":{\"id\":\"codex-thread-43\"}}}\n".to_vec(),
            b"{\"id\":5,\"result\":{}}\n".to_vec(),
        ],
        5,
    );
    assert_eq!(
        run.session_id().unwrap().as_deref(),
        Some("codex-thread-42")
    );
    run.send_message(AgentMessage {
        text: SessionCommand::Clear.encode(),
    })
    .unwrap();
    let events = std::iter::from_fn(|| run.next_event(400).unwrap()).collect::<Vec<_>>();
    let kinds = events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>();
    assert_eq!(kinds, [ai6::CLEARED_EVENT, "completed"], "{events:?}");
    let change = SessionChange::of(&events[0]).unwrap();
    assert_eq!(change.session_id.as_deref(), Some("codex-thread-43"));
    assert_eq!(
        run.session_id().unwrap().as_deref(),
        Some("codex-thread-43")
    );
    run.send_message(AgentMessage {
        text: "after the clear".to_owned(),
    })
    .unwrap();
    let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
    let messages = written
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert!(
        messages
            .iter()
            .any(|message| message["method"] == "thread/start")
    );
    let turn = messages
        .iter()
        .find(|message| message["method"] == "turn/start")
        .expect("the next message is a turn");
    assert_eq!(turn["params"]["threadId"], "codex-thread-43");
    let handler = CodexHandler::try_from(CodexConfig::default()).unwrap();
    let commands = handler.session_commands().unwrap();
    assert!(commands.compact && commands.clear);
}

/// The app server's replies as ConPTY renders them on Windows: mode and title sequences
/// first, CRLF line ends, a cursor move between lines, and a reply longer than the
/// terminal broken with CRLF and a cursor move.
#[test]
fn replies_rendered_by_conpty_read_as_the_lines_codex_wrote() {
    let delta = "d".repeat(5_000);
    let notification =
        format!("{{\"method\":\"item/agentMessage/delta\",\"params\":{{\"delta\":\"{delta}\"}}}}");
    let (head, tail) = notification.split_at(2_000);
    let input = b"\x1b[?9001h\x1b[?1004h\x1b[m\x1b]0;C:\\bin\\codex.exe\x07\x1b[?25h\r\n".to_vec();
    let mut first = input;
    let mut second =
        b"\x1b[5;1H{\"id\":2,\"result\":{\"thread\":{\"id\":\"codex-thread-42\"}}}\r\n".to_vec();
    second.extend_from_slice(head.as_bytes());
    second.extend_from_slice(b"\r\n\x1b[23;2000H");
    second.extend_from_slice(tail.as_bytes());
    second.extend_from_slice(b"\r\n");
    first.extend_from_slice(b"{\"id\":1,\"result\":{}}\r\n\x1b[?25l");
    let terminal = ScriptedTerminal::new(vec![first, second], 2);
    let spec = terminal.spec.clone();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-test".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let run = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-42".parse().unwrap(),
                run_id: RunId::try_new("codex-thread-42").unwrap(),
                message: None,
                working_directory: "C:\\station\\mission-42".to_owned(),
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
        .unwrap();
    let event = run.next_event(50).unwrap().unwrap();
    assert_eq!(
        (event.kind.as_str(), event.text.as_deref()),
        ("text", Some(&*delta))
    );
    assert_eq!(spec.lock().unwrap().as_ref().unwrap().cols, STREAM_COLS);
}

#[test]
fn resume_rejects_a_different_thread_and_closes_the_provider_process() {
    let terminal = ScriptedTerminal::new(
        vec![
            b"{\"id\":1,\"result\":{}}\n".to_vec(),
            b"{\"id\":2,\"result\":{\"thread\":{\"id\":\"different-thread\"}}}\n".to_vec(),
        ],
        2,
    );
    let killed = terminal.killed.clone();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-test".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();

    let result = handler.resume(
        AgentResume {
            clearance: "field".to_owned(),
            mission_id: "mission-42".parse().unwrap(),
            run_id: RunId::try_new("codex-thread-42").unwrap(),
            message: None,
            working_directory: "C:\\station\\mission-42".to_owned(),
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
    );

    assert!(result.is_err());
    assert!(killed.load(Ordering::Acquire));
}

#[test]
fn a_start_from_a_ledger_that_fails_leaves_no_rollout_behind() {
    let codex_home = tempfile::tempdir().unwrap();
    let ledger = ai6::StartLedger::from_text(&format!("{}\n", [r#"{"format":"coqui-acp-history","version":1,"id":"5f0f6d6e-3f3c-4f1a-8a52-1c1e6f0b9a77","origin":{"harness":"claude"}}"#,
            r#"{"method":"session/prompt","params":{"prompt":[{"type":"text","text":"fix the parser"}]}}"#,
            r#"{"method":"history/turn_end","params":{"stopReason":"end_turn"}}"#,
        ].join("\n"))).unwrap();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-test".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let terminal = ScriptedTerminal::new(Vec::new(), 1).ending(Ending::Eof);
    let request = AgentStart {
        mission_id: "mission-42".parse().unwrap(),
        agent_id: "007".to_owned(),
        prompt: "continue".to_owned(),
        initial_context: Vec::new(),
        working_directory: "/work".to_owned(),
        clearance: "field".to_owned(),
        environment: BTreeMap::from([(
            "CODEX_HOME".to_owned(),
            codex_home.path().to_string_lossy().into_owned(),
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
        ledger: Some(ledger),
        cache_lifetime: Default::default(),
    };
    assert!(handler.start(request, terminal.into_object()).is_err());
    let sessions = codex_home.path().join("sessions");
    let mut left = Vec::new();
    let mut pending = vec![sessions];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                pending.push(entry.path());
            } else {
                left.push(entry.path());
            }
        }
    }
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_resume_codex_would_run_outside_the_hosts_environment_is_an_unsupported_start_naming_why() {
    let words = "this thread would run in Codex's own environment, not in the environment \
                     `theater` it was given: start a new thread";
    let failed = started_with(CodexError::Refused(words.to_owned()));
    assert_eq!(failed.status, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(
        failed.to_string().contains("start a new thread"),
        "{failed}"
    );
}

#[test]
fn start_with_a_claude_ledger_writes_a_codex_rollout_and_resumes_it() {
    let codex_home = tempfile::tempdir().unwrap();
    let session = "7a1f0d3e-0c11-4a55-9d1e-2f6c4b8a9e10";
    let ledger = ai6::StartLedger::from_text(&format!("{}\n", [r#"{"format":"coqui-acp-history","version":1,"id":"5f0f6d6e-3f3c-4f1a-8a52-1c1e6f0b9a77","origin":{"harness":"claude"}}"#,
            r#"{"method":"session/prompt","params":{"prompt":[{"type":"text","text":"fix the parser"}]}}"#,
            // The tool call as the Station records it: its title, no input or output.
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"ai6-call-1","title":"Read","kind":"other","status":"completed"}}}"#,
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}}}}"#,
            r#"{"method":"history/turn_end","params":{"stopReason":"end_turn"}}"#,
        ].join("\n"))).unwrap()
    .session(session);
    let terminal = ScriptedTerminal::new(
        vec![
            b"{\"id\":1,\"result\":{}}\n".to_vec(),
            format!("{{\"id\":2,\"result\":{{\"thread\":{{\"id\":\"{session}\"}}}}}}\n")
                .into_bytes(),
            b"{\"id\":3,\"result\":{\"data\":[]}}\n".to_vec(),
            b"{\"id\":4,\"result\":{\"turn\":{\"id\":\"turn-1\"}}}\n".to_vec(),
        ],
        4,
    );
    let writes = terminal.writes.clone();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-test".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let run = handler
        .start(
            AgentStart {
                mission_id: "mission-42".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "continue".to_owned(),
                initial_context: Vec::new(),
                working_directory: "/work".to_owned(),
                clearance: "field".to_owned(),
                environment: BTreeMap::from([(
                    "CODEX_HOME".to_owned(),
                    codex_home.path().to_string_lossy().into_owned(),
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
                ledger: Some(ledger),
                cache_lifetime: Default::default(),
            },
            terminal.into_object(),
        )
        .unwrap();
    assert_eq!(run.session_id().unwrap().as_deref(), Some(session));
    let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
    let messages: Vec<Value> = written
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(messages[2]["method"], "thread/resume");
    assert_eq!(messages[2]["params"]["threadId"], session);
    assert_eq!(messages[4]["method"], "turn/start");
    assert_eq!(messages[4]["params"]["input"][0]["text"], "continue");

    let mut rollouts = Vec::new();
    fn walk(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else {
                    found.push(path);
                }
            }
        }
    }
    walk(&codex_home.path().join("sessions"), &mut rollouts);
    assert_eq!(rollouts.len(), 1, "{rollouts:?}");
    let body = std::fs::read_to_string(&rollouts[0]).unwrap();
    assert!(body.contains("fix the parser"), "{body}");
    assert!(body.contains("Read"), "the tool call by its title: {body}");
}
