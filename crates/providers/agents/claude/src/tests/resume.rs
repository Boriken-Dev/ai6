//! Starting, resuming, interrupting, compacting and clearing a Run, and the Runs another handler wrote.

use super::*;

#[test]
fn a_harness_the_station_closed_is_not_reported_as_having_exited() {
    let shared = Arc::new(Shared::new(None, None, Arc::new(Link::default())));
    let run = ClaudeRun {
        session: None,
        shared: Arc::clone(&shared),
        _private: None,
    };
    run.close().unwrap();
    shared.ended("Claude Code exited with code 1 before completing the session");
    assert!(
        run.next_event(0).unwrap().is_none(),
        "the exit the close caused is no failed event"
    );
    // One that ends by itself still is reported.
    let alone = Arc::new(Shared::new(None, None, Arc::new(Link::default())));
    let run = ClaudeRun {
        session: None,
        shared: Arc::clone(&alone),
        _private: None,
    };
    alone.ended("Claude Code exited with code 1 before completing the session");
    assert_eq!(run.next_event(0).unwrap().unwrap().kind, "failed");
}

#[test]
fn a_runs_transcript_is_found_under_its_configuration_directory() {
    let config = tempfile::tempdir().unwrap();
    let project = config.path().join("projects").join("-work-repo");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("abc-123.jsonl"), "{}\n").unwrap();
    let query = |run: &str| RunRecordQuery {
        run_id: run.to_owned(),
        working_directory: "/work/repo".to_owned(),
        environment: BTreeMap::from([(
            "CLAUDE_CONFIG_DIR".to_owned(),
            config.path().to_string_lossy().into_owned(),
        )]),
    };
    let found = claude_record(&query("abc-123")).unwrap();
    assert_eq!(
        std::path::PathBuf::from(found.path),
        project.join("abc-123.jsonl")
    );
    assert_eq!(found.format, RECORD_FORMAT);
    assert!(claude_record(&query("other")).is_none());
    assert!(claude_record(&query("../abc-123")).is_none());
}

#[test]
fn process_run_restarts_and_resumes_with_the_same_provider_id() {
    let terminal = ProcessTerminal::new();
    let run_id = RunId::try_new("claude-process-session-42").unwrap();
    let environment =
        BTreeMap::from([("CLAUDE_FIXTURE_RUN_ID".to_owned(), run_id.to_string())]);
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-process-fixture".to_owned(),
        ..ClaudeConfig::default()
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
                model: Some("sonnet".to_owned()),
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
        event.kind == "completed" && event.text.as_deref() == Some("first process turn")
    }));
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
                model: Some("sonnet".to_owned()),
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
    let resumed_events = read_to_completion(&resumed);
    assert_eq!(resumed.session_id().unwrap(), Some(run_id.to_string()));
    assert!(resumed_events.iter().any(|event| {
        event.kind == "completed" && event.text.as_deref() == Some("resumed process turn")
    }));
    resumed.close().unwrap();

    let specs = terminal.specs.lock().unwrap();
    assert_eq!(specs.len(), 2);
    assert!(
        specs[0]
            .argv
            .iter()
            .all(|arg| !arg.starts_with("--append-system-prompt=")),
        "the context goes through a file"
    );
    assert_eq!(
        terminal.contexts.lock().unwrap()[0].as_deref(),
        Some("context before the prompt")
    );
    assert!(
        specs[1]
            .argv
            .iter()
            .any(|argument| *argument == format!("--resume={run_id}"))
    );
}

/// A terminal whose Claude Code reads `initialize` and never answers it.
struct MuteTerminal;

impl AgentTerminal for MuteTerminal {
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
        let mut run = ResumeTerminalRun::new(Vec::new(), Arc::default(), false);
        run.mute = true;
        Ok(run.into_object())
    }
}

/// The wait for Claude Code's `initialize` answer is the configured one, not a fixed 30 s: a
/// host whose Claude Code runs several `SessionStart` hooks first needs more, and a test
/// needs less.
#[test]
fn a_claude_code_that_never_answers_initialize_fails_the_start_after_the_configured_wait() {
    let config = ClaudeConfig {
        initialize_wait_ms: 300,
        ..ClaudeConfig::default()
    };
    let started = Instant::now();
    let error = match open(Opening {
        config: &config,
        terminal: MuteTerminal.into_object(),
        flags: Vec::new(),
        cwd: "/work",
        environment: BTreeMap::new(),
        session: SessionStart::Chosen,
        expected_run_id: None,
        restricted: None,
        private: None,
        minimum_version: None,
        loadout: RunLoadout::default(),
    }) {
        Ok(_) => panic!("a Claude Code that never answered started"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("did not answer"), "{error}");
    assert!(
        error.contains("300ms"),
        "the configured wait is named: {error}"
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_start_from_a_ledger_that_fails_leaves_no_transcript_behind() {
    let config_dir = tempfile::tempdir().unwrap();
    let ledger = ai6::StartLedger::from_text(&format!("{}\n", [r#"{"format":"coqui-acp-history","version":1,"id":"5f0f6d6e-3f3c-4f1a-8a52-1c1e6f0b9a77","origin":{"harness":"codex"}}"#,
            r#"{"method":"session/prompt","params":{"prompt":[{"type":"text","text":"fix the parser"}]}}"#,
            r#"{"method":"history/turn_end","params":{"stopReason":"end_turn"}}"#,
        ].join("\n"))).unwrap();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        initialize_wait_ms: 300,
        ..ClaudeConfig::default()
    })
    .unwrap();
    let mut request = start_request("continue", None);
    request.working_directory = "/work".to_owned();
    request.environment.insert(
        "CLAUDE_CONFIG_DIR".to_owned(),
        config_dir.path().to_string_lossy().into_owned(),
    );
    request.ledger = Some(ledger);
    assert!(handler.start(request, MuteTerminal.into_object()).is_err());
    let mut left = Vec::new();
    for project in std::fs::read_dir(config_dir.path().join("projects"))
        .into_iter()
        .flatten()
        .flatten()
    {
        left.extend(std::fs::read_dir(project.path()).unwrap().flatten());
    }
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn an_empty_prompt_sends_nothing_and_a_prompt_is_sent() {
    let (started, writes) = start_on(Some("2.1.326"), start_request("", None));
    let run = started.unwrap();
    assert!(!written(&writes).contains("\"type\":\"user\""));
    run.send_message(AgentMessage {
        text: "now".to_owned(),
    })
    .unwrap();
    // The positive control: a prompt is seen written, so the silence above means nothing was sent.
    let (started, writes) = start_on(Some("2.1.326"), start_request("hello", None));
    started.unwrap();
    let written = written(&writes);
    assert!(
        written.contains("\"type\":\"user\"") && written.contains("hello"),
        "{written}"
    );
}

#[test]
fn resume_uses_the_provider_id_and_stream_json_message() {
    let run_id = RunId::try_new("claude-session-42").unwrap();
    let spec = Arc::new(Mutex::new(None));
    let writes = Arc::new(Mutex::new(Vec::new()));
    let hold = Arc::new(AtomicBool::new(true));
    let terminal = HeldTerminal {
        spec: spec.clone(),
        input:
            b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-42\"}\n"
                .to_vec(),
        writes: writes.clone(),
        hold: hold.clone(),
    };
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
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
                model: Some("sonnet".to_owned()),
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

    assert_eq!(
        run.session_id().unwrap(),
        None,
        "unknown until Claude reports it"
    );
    hold.store(false, Ordering::Release);
    let event = run.next_event(2_000).unwrap().unwrap();
    assert_eq!(event.kind, "system");
    assert_eq!(run.session_id().unwrap(), Some(run_id.to_string()));

    let spec = spec.lock().unwrap().clone().unwrap();
    assert!(
        spec.argv
            .iter()
            .any(|argument| argument == "--resume=claude-session-42")
    );
    assert!(spec.argv.iter().any(|arg| arg == "--model=sonnet"));
    assert!(spec.argv.iter().any(|arg| arg == "--effort=high"));
    assert_eq!(spec.cwd.as_deref(), Some("C:\\station\\mission-42"));
    assert_eq!(
        spec.env.as_ref().unwrap().get("TOKEN").map(String::as_str),
        Some("fresh")
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline
        && !String::from_utf8_lossy(&writes.lock().unwrap()).contains("\"user\"")
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
    let message = written
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|message| message["type"] == "user")
        .expect("the message was written");
    assert_eq!(message["type"], "user");
    assert_eq!(
        message["message"]["content"][0]["text"],
        "continue the same Run"
    );
}

/// Claude Code's stream as ConPTY renders it on Windows: mode and title sequences first, a
/// CRLF after each line, the echoed input, and a line longer than the terminal broken
/// with CRLF and a cursor move.
#[test]
fn a_stream_rendered_by_conpty_reads_as_the_lines_claude_wrote() {
    let long = "w".repeat(20_000);
    let assistant = format!(
        "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{long}\"}}]}}}}"
    );
    let (head, tail) = assistant.split_at(9_000);
    let mut input =
        b"\x1b[?9001h\x1b[?1004h\x1b[m\x1b]0;C:\\bin\\claude.exe\x07\x1b[?25h\r\n".to_vec();
    input.extend_from_slice(
        b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-42\"}\r\n",
    );
    input.extend_from_slice(b"{\"type\":\"user\",\"message\":{\"role\":\"user\"}}\r\n");
    input.extend_from_slice(head.as_bytes());
    input.extend_from_slice(b"\r\n\x1b[23;9000H");
    input.extend_from_slice(tail.as_bytes());
    input.extend_from_slice(b"\r\n\x1b[?25l{\"type\":\"result\",\"result\":\"done\"}\r\n");
    let spec = Arc::new(Mutex::new(None));
    let terminal = ResumeTerminal {
        spec: spec.clone(),
        input,
        after_clear: "",
        writes: Arc::new(Mutex::new(Vec::new())),
    };
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let run = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-42".parse().unwrap(),
                run_id: RunId::try_new("claude-session-42").unwrap(),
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
    let kinds_and_texts = std::iter::from_fn(|| run.next_event(400).unwrap())
        .map(|event| (event.kind, event.text))
        .collect::<Vec<_>>();
    assert_eq!(
        kinds_and_texts,
        [
            ("system".to_owned(), None),
            ("text".to_owned(), Some(long)),
            ("completed".to_owned(), Some("done".to_owned())),
        ]
    );
    assert_eq!(spec.lock().unwrap().as_ref().unwrap().cols, STREAM_COLS);
}

/// An interrupt is one stream-json control request; Claude's answers to it, the idle
/// `success` Claude Code 2.1.310 sends and an `error`, are consumed, never events.
#[test]
fn interrupt_writes_a_control_request_and_consumes_its_response() {
    let mut input =
        b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-42\"}\n"
            .to_vec();
    input.extend_from_slice(
        b"{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\
              \"request_id\":\"ai6-interrupt-1\",\"response\":{\"still_queued\":[]}}}\n",
    );
    input.extend_from_slice(
        b"{\"type\":\"control_response\",\"response\":{\"subtype\":\"error\",\
              \"request_id\":\"ai6-interrupt-2\",\"error\":\"no turn to interrupt\"}}\n",
    );
    input.extend_from_slice(b"{\"type\":\"result\",\"result\":\"stopped\"}\n");
    let writes = Arc::new(Mutex::new(Vec::new()));
    let terminal = ResumeTerminal {
        spec: Arc::new(Mutex::new(None)),
        input,
        after_clear: "",
        writes: writes.clone(),
    };
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let run = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-42".parse().unwrap(),
                run_id: RunId::try_new("claude-session-42").unwrap(),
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

    run.interrupt().unwrap();
    run.interrupt().unwrap();

    // The driver writes on a thread of its own.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline
        && String::from_utf8_lossy(&writes.lock().unwrap())
            .matches("\"interrupt\"")
            .count()
            < 2
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
    assert!(!written.contains('\u{3}'), "no ^C byte reaches the stream");
    // The driver numbers its own requests: the shape is the contract, the id is its own.
    let mut requests = written
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|request| request.pointer("/request/subtype") == Some(&json!("interrupt")))
        .collect::<Vec<_>>();
    assert!(requests.iter().all(|request| {
        request["request_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    }));
    for request in &mut requests {
        request.as_object_mut().unwrap().remove("request_id");
    }
    let interrupt = json!({"type": "control_request", "request": { "subtype": "interrupt" }});
    assert_eq!(requests, [interrupt.clone(), interrupt]);
    assert!(written.ends_with('\n'));

    let kinds_and_texts = std::iter::from_fn(|| run.next_event(400).unwrap())
        .map(|event| (event.kind, event.text))
        .collect::<Vec<_>>();
    assert_eq!(
        kinds_and_texts,
        [
            ("system".to_owned(), None),
            ("completed".to_owned(), Some("stopped".to_owned())),
        ]
    );
}

/// A resumed Run on a terminal whose Claude Code writes `stream`; the writes are kept.
fn resumed_on(stream: &str) -> (Object<dyn ai6::AgentSession>, Arc<Mutex<Vec<u8>>>) {
    resumed_on_with_clear(stream, "")
}

fn resumed_on_with_clear(
    stream: &str,
    after_clear: &'static str,
) -> (Object<dyn ai6::AgentSession>, Arc<Mutex<Vec<u8>>>) {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let terminal = ResumeTerminal {
        spec: Arc::new(Mutex::new(None)),
        input: stream.as_bytes().to_vec(),
        after_clear,
        writes: writes.clone(),
    };
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let run = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-42".parse().unwrap(),
                run_id: RunId::try_new("claude-session-42").unwrap(),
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

/// What the driver wrote as user messages, by text.
fn written_texts(writes: &Arc<Mutex<Vec<u8>>>) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
        let texts = written
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|value| value["type"] == "user")
            .filter_map(|value| {
                value
                    .pointer("/message/content/0/text")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>();
        if !texts.is_empty() || Instant::now() > deadline {
            return texts;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `/compact` is a user turn in stream-json input. Claude Code 2.1.326 answers it with
/// `status: compacting`, a `compact_boundary` that counts the tokens before and after, and a
/// `result`; the lines here are those it wrote, cut to what the handler reads.
#[test]
fn a_compaction_is_a_slash_command_and_its_boundary_counts_the_tokens() {
    let stream = concat!(
        "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-42\"}\n",
        "{\"type\":\"system\",\"subtype\":\"status\",\"status\":\"compacting\",\"session_id\":\"claude-session-42\"}\n",
        "{\"type\":\"system\",\"subtype\":\"status\",\"status\":null,\"compact_result\":\"success\",\"session_id\":\"claude-session-42\"}\n",
        "{\"type\":\"system\",\"subtype\":\"compact_boundary\",\"session_id\":\"claude-session-42\",\"compact_metadata\":{\"trigger\":\"manual\",\"pre_tokens\":23879,\"post_tokens\":2830,\"cumulative_dropped_tokens\":21049}}\n",
        "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"num_turns\":0,\"session_id\":\"claude-session-42\"}\n",
    );
    let (run, writes) = resumed_on(stream);
    run.send_message(AgentMessage {
        text: SessionCommand::Compact {
            focus: Some("keep the\nfruit words".to_owned()),
        }
        .encode(),
    })
    .unwrap();
    assert_eq!(
        written_texts(&writes),
        ["/compact keep the fruit words".to_owned()]
    );
    let events = std::iter::from_fn(|| run.next_event(400).unwrap()).collect::<Vec<_>>();
    let kinds = events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        ["system", "system", "system", "compacted", "completed"]
    );
    let change = SessionChange::of(&events[3]).unwrap();
    assert_eq!(change.trigger.as_deref(), Some("manual"));
    assert_eq!(
        (change.tokens_before, change.tokens_after),
        (Some(23879), Some(2830))
    );
}

/// A compaction Claude Code could not make is a `compact_result: failed` status, and its
/// `result` is still a success: the event is what tells the Station nothing changed.
#[test]
fn a_failed_compaction_is_reported_and_the_turn_still_ends() {
    let stream = concat!(
        "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-42\"}\n",
        "{\"type\":\"system\",\"subtype\":\"status\",\"status\":null,\"compact_result\":\"failed\",\"compact_error\":\"Not enough messages to compact.\"}\n",
        "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"num_turns\":0}\n",
    );
    let (run, _writes) = resumed_on(stream);
    run.send_message(AgentMessage {
        text: SessionCommand::Compact { focus: None }.encode(),
    })
    .unwrap();
    let events = std::iter::from_fn(|| run.next_event(400).unwrap()).collect::<Vec<_>>();
    let failed = events
        .iter()
        .find(|event| event.kind == ai6::COMPACT_FAILED_EVENT)
        .expect("the failure is an event");
    assert_eq!(
        failed.text.as_deref(),
        Some("Not enough messages to compact.")
    );
    assert_eq!(events.last().unwrap().kind, "completed");
}

/// `/clear` keeps the process and gives the conversation a new session id, which `session_id`
/// then answers. The line order is Claude Code 2.1.326's.
#[test]
fn a_clear_keeps_the_run_and_takes_the_new_session_id() {
    let stream = concat!(
        "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-42\"}\n",
        "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"claude-session-42\"}\n",
        "{\"type\":\"conversation_reset\",\"new_conversation_id\":\"conv-9\",\"trigger\":\"clear\",\"session_id\":\"claude-session-42\"}\n",
        "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-43\"}\n",
        "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"num_turns\":0,\"session_id\":\"claude-session-43\"}\n",
    );
    let writes = Arc::new(Mutex::new(Vec::new()));
    let terminal = ResumeTerminal {
        spec: Arc::new(Mutex::new(None)),
        input: stream.as_bytes().to_vec(),
        after_clear: "",
        writes: writes.clone(),
    };
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let run = handler
        .start(
            AgentStart {
                mission_id: "mission-42".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "first".to_owned(),
                initial_context: Vec::new(),
                working_directory: "C:\\station\\mission-42".to_owned(),
                clearance: "field".to_owned(),
                environment: BTreeMap::new(),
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
    run.send_message(AgentMessage {
        text: SessionCommand::Clear.encode(),
    })
    .unwrap();
    assert!(written_texts(&writes).contains(&"first".to_owned()));
    let events = std::iter::from_fn(|| run.next_event(400).unwrap()).collect::<Vec<_>>();
    let kinds = events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        ["system", "completed", "cleared", "system", "completed"]
    );
    assert_eq!(
        SessionChange::of(&events[2]).unwrap().trigger.as_deref(),
        Some("clear")
    );
    assert_eq!(
        run.session_id().unwrap().as_deref(),
        Some("claude-session-43")
    );
}

/// A resumed Run clears too: the new session id, which Claude Code reports after the reset the
/// Station asked for, is the one the Run holds from then on, and no line of it is refused.
#[test]
fn a_resumed_run_clears_and_takes_the_new_session_id() {
    let initial =
        "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-42\"}\n";
    let after_clear = concat!(
        "{\"type\":\"conversation_reset\",\"new_conversation_id\":\"conv-9\",\"trigger\":\"clear\",\"session_id\":\"claude-session-42\"}\n",
        "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-43\"}\n",
        "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"num_turns\":0,\"session_id\":\"claude-session-43\"}\n",
    );
    let (run, writes) = resumed_on_with_clear(initial, after_clear);
    let next_event = || {
        run.next_event(5_000)
            .unwrap_or_else(|error| panic!("Claude event refused: {error}"))
            .expect("Claude wrote the next event")
    };
    let initial = next_event();
    run.send_message(AgentMessage {
        text: SessionCommand::Clear.encode(),
    })
    .unwrap();
    let events = [initial, next_event(), next_event(), next_event()];
    assert_eq!(written_texts(&writes), ["/clear".to_owned()]);
    let kinds = events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        ["system", "cleared", "system", "completed"],
        "{events:?}"
    );
    assert!(run.next_event(0).unwrap().is_none());
    assert_eq!(
        run.session_id().unwrap().as_deref(),
        Some("claude-session-43")
    );
}

/// A session id that differs with no clear asked for is still the wrong Run.
#[test]
fn another_session_without_a_clear_is_still_refused() {
    let stream =
        "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-session-99\"}\n";
    let (run, _writes) = resumed_on(stream);
    let error = loop {
        match run.next_event(400) {
            Err(error) => break error,
            Ok(Some(_)) => {}
            Ok(None) => panic!("the wrong Run was not refused"),
        }
    };
    assert!(error.to_string().contains("different Run"), "{error}");
}

#[test]
fn a_command_form_that_is_not_a_command_is_refused_not_sent() {
    let (run, writes) = resumed_on("");
    let refused = run
        .send_message(AgentMessage {
            text: format!("{}{{\"command\":\"reboot\"}}", ai6::SESSION_COMMAND_PREFIX),
        })
        .unwrap_err();
    assert!(refused.to_string().contains("session command"), "{refused}");
    assert!(written_texts_now(&writes).is_empty());
}

fn written_texts_now(writes: &Arc<Mutex<Vec<u8>>>) -> Vec<String> {
    let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
    written
        .lines()
        .filter(|line| line.contains("\"user\""))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_handler_says_it_compacts_and_clears() {
    let handler = ClaudeHandler::try_from(ClaudeConfig::default()).unwrap();
    let commands = handler.session_commands().unwrap();
    assert!(commands.compact && commands.clear);
}

#[test]
fn a_restricted_run_that_calls_a_tool_is_ended() {
    let call = |tool: &str| {
        format!(
            "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\
                 \"name\":\"{tool}\"}}]}}}}\n"
        )
    };
    for (answer_only, assistant, tool, ends) in [
        (true, None, "Bash", true),
        (true, None, "mcp__moneypenny__board", true),
        (
            false,
            Some(AssistantMode::moneypenny()),
            "mcp__moneypenny__board",
            false,
        ),
        (
            false,
            Some(AssistantMode::moneypenny()),
            "mcp__other__read",
            true,
        ),
        (false, None, "Bash", false),
    ] {
        let mut input =
            b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}\n".to_vec();
        input.extend_from_slice(call(tool).as_bytes());
        input.extend_from_slice(b"{\"type\":\"result\",\"result\":\"done\"}\n");
        let handler = ClaudeHandler::try_from(ClaudeConfig {
            executable: "claude-test".to_owned(),
            ..ClaudeConfig::default()
        })
        .unwrap();
        let run = handler
            .resume(
                AgentResume {
                    clearance: "desk".to_owned(),
                    mission_id: "mission-42".parse().unwrap(),
                    run_id: RunId::try_new("s-1").unwrap(),
                    message: None,
                    working_directory: "C:\\station\\mission-42".to_owned(),
                    environment: assistant_environment(),
                    model: None,
                    effort: None,
                    max_cost_micro_usd: None,
                    project_settings: false,
                    project_mcp: false,
                    answer_only,
                    assistant,
                    initial_context: Vec::new(),
                    overlays: Default::default(),
                    loadout: Default::default(),
                    web: Default::default(),
                    cache_lifetime: Default::default(),
                },
                ResumeTerminal {
                    spec: Arc::new(Mutex::new(None)),
                    input,
                    after_clear: "",
                    writes: Arc::new(Mutex::new(Vec::new())),
                }
                .into_object(),
            )
            .unwrap();
        let kinds = std::iter::from_fn(|| run.next_event(400).unwrap())
            .map(|event| (event.kind, event.text))
            .collect::<Vec<_>>();
        if ends {
            assert_eq!(kinds.len(), 2, "{tool}: {kinds:?}");
            assert_eq!(kinds[1].0, "failed");
            let reason = kinds[1].1.as_deref().unwrap();
            assert!(reason.contains(tool), "{reason}");
        } else {
            assert_eq!(
                kinds.last().map(|(kind, _)| kind.as_str()),
                Some("completed"),
                "{tool}: {kinds:?}"
            );
        }
    }
}

#[test]
fn resume_rejects_a_different_run_reported_by_claude() {
    let terminal = ResumeTerminal {
        spec: Arc::new(Mutex::new(None)),
        input: b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"different-run\"}\n"
            .to_vec(),
        after_clear: "",
        writes: Arc::new(Mutex::new(Vec::new())),
    };
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let run = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-42".parse().unwrap(),
                run_id: RunId::try_new("claude-session-42").unwrap(),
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
    let error = match run.next_event(400) {
        Ok(event) => panic!("a different provider ID was read as {event:?}"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("different Run"), "{error}");
    assert_eq!(run.session_id().unwrap().as_deref(), Some("different-run"));
}

/// Claude Code with stream-json input writes nothing until it has read a message, so a
/// resume that waited for its output before sending one would never see any.
#[test]
fn resume_sends_its_message_at_once_to_a_harness_silent_until_it_reads_input() {
    let terminal = ProcessTerminal::new();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-silent-fixture".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let resumed = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-silent".parse().unwrap(),
                run_id: RunId::try_new("claude-silent-run").unwrap(),
                message: Some("are you there?".to_owned()),
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                environment: BTreeMap::from([(
                    "CLAUDE_FIXTURE_RUN_ID".to_owned(),
                    "claude-silent-run".to_owned(),
                )]),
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
    // Completing at all shows it sent the message before waiting for output.
    let events = read_to_completion(&resumed);
    assert!(events.iter().any(|event| {
        event.kind == "completed" && event.text.as_deref() == Some("are you there?")
    }));
    assert_eq!(
        resumed.session_id().unwrap().as_deref(),
        Some("claude-silent-run")
    );
    resumed.close().unwrap();
}

#[test]
fn a_message_with_images_reaches_claude_as_image_blocks_before_its_text() {
    let message = ai6::MessageContent {
        text: "What is wrong here?".to_owned(),
        images: vec![ai6::MessageImage {
            media_type: "image/png".to_owned(),
            data: "iVBORw0KGgo=".to_owned(),
        }],
    }
    .encode();
    assert_eq!(
        user_input(&message),
        serde_json::json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": [
                    {"type": "image", "source": {"type": "base64",
                        "media_type": "image/png", "data": "iVBORw0KGgo="}},
                    {"type": "text", "text": "What is wrong here?"}
                ]
            }
        })
    );
    assert_eq!(
        ClaudeHandler::try_from(ClaudeConfig::default())
            .unwrap()
            .image_input()
            .unwrap(),
        None
    );
}

#[test]
fn input_fixture_keeps_the_provider_stream_json_message_shape() {
    let encoded = user_input("continue the Mission");
    assert_eq!(
        encoded,
        serde_json::json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": [{ "type": "text", "text": "continue the Mission" }]
            }
        })
    );
}

#[test]
fn result_fixture_maps_to_a_completed_event() {
    let value = serde_json::json!({
        "type": "result",
        "session_id": "claude-session-7",
        "result": "Mission work finished"
    });
    let event = decoded(&value, br#"{"type":"result"}"#.to_vec()).unwrap();
    assert_eq!(event.kind, "completed");
    assert_eq!(event.text.as_deref(), Some("Mission work finished"));
    assert_eq!(value["session_id"], "claude-session-7");
}

#[test]
fn start_with_a_codex_ledger_writes_a_claude_transcript_and_resumes_it() {
    let config_dir = tempfile::tempdir().unwrap();
    let session = "7a1f0d3e-0c11-4a55-9d1e-2f6c4b8a9e10";
    let ledger = ai6::StartLedger::from_text(&format!("{}\n", [r#"{"format":"coqui-acp-history","version":1,"id":"5f0f6d6e-3f3c-4f1a-8a52-1c1e6f0b9a77","origin":{"harness":"codex"}}"#,
            r#"{"method":"session/prompt","params":{"prompt":[{"type":"text","text":"fix the parser"}]}}"#,
            // The tool call as the Station records it: its title, no input or output.
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"ai6-call-1","title":"Read","kind":"other","status":"completed"}}}"#,
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}}}}"#,
            r#"{"method":"history/turn_end","params":{"stopReason":"end_turn"}}"#,
        ].join("\n"))).unwrap()
    .session(session);
    let spec = Arc::new(Mutex::new(None));
    let writes = Arc::new(Mutex::new(Vec::new()));
    let hold = Arc::new(AtomicBool::new(false));
    let terminal = HeldTerminal {
        spec: spec.clone(),
        input: format!(
            "{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"{session}\"}}\n"
        )
        .into_bytes(),
        writes: writes.clone(),
        hold,
    };
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let mut request = start_request("continue", None);
    request.working_directory = "/work".to_owned();
    request.environment.insert(
        "CLAUDE_CONFIG_DIR".to_owned(),
        config_dir.path().to_string_lossy().into_owned(),
    );
    request.ledger = Some(ledger);
    let run = handler.start(request, terminal.into_object()).unwrap();

    let spec = spec.lock().unwrap().clone().unwrap();
    assert!(
        spec.argv
            .iter()
            .any(|arg| arg == &format!("--resume={session}")),
        "{:?}",
        spec.argv
    );
    let event = run.next_event(2_000).unwrap().unwrap();
    assert_eq!(event.kind, "system");
    assert_eq!(run.session_id().unwrap().as_deref(), Some(session));

    let mut transcripts = Vec::new();
    for entry in std::fs::read_dir(config_dir.path().join("projects")).unwrap() {
        for file in std::fs::read_dir(entry.unwrap().path()).unwrap() {
            transcripts.push(file.unwrap().path());
        }
    }
    assert_eq!(transcripts.len(), 1, "{transcripts:?}");
    let body = std::fs::read_to_string(&transcripts[0]).unwrap();
    assert!(body.contains("fix the parser"), "{body}");
    assert!(body.contains("Read"), "the tool call by its title: {body}");
}
