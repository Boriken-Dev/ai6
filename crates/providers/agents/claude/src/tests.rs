//! Tests of the handler: what several topics share; the rest by topic in `tests/`.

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

use super::*;
use ai6::directorates::q::terminal::{
    ExitInfo, READ_TIMED_OUT, STREAM_COLS, Spec, TerminalRun,
};
use ai6::guatiao::{FromValue, ToValue};
use std::collections::VecDeque;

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

/// Claude Code 2.1.316's answer to `initialize`, cut to what the listing reads, with the
/// `account` it also carries: that is never read.
fn initialize_answer() -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "ai6-models",
            "response": {
                "account": {"email": "someone@example.invalid"},
                "models": [
                    {"value": "default", "resolvedModel": "claude-opus-5-5",
                     "displayName": "Default (recommended)",
                     "description": "Use the default model", "supportsEffort": true},
                    {"value": "claude-haiku-5-5", "resolvedModel": "claude-haiku-5-5",
                     "displayName": "Haiku"},
                    {"value": "opus", "displayName": "Opus", "supportsEffort": true,
                     "supportedEffortLevels": ["low", "high"]},
                    {"displayName": "no value: not a model"}
                ]
            }
        }
    })
}

#[test]
fn the_models_claude_code_lists_are_read_from_its_initialize_answer() {
    let answer = models_of(&InitializeAnswer::deserialize(initialize_answer()).unwrap());
    let models = answer.value().expect("the models are known");
    let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["default", "claude-haiku-5-5", "opus"]);
    assert_eq!(models[0].name.as_deref(), Some("Default (recommended)"));
    assert_eq!(
        models[0].description.as_deref(),
        Some("Use the default model (resolves to claude-opus-5-5)")
    );
    assert_eq!(models[1].description, None, "an id that resolves to itself");
    assert!(
        !format!("{answer:?}").contains("someone@example"),
        "the account is never read"
    );
}

#[test]
fn a_model_lists_the_efforts_it_takes_and_none_where_it_takes_none() {
    let answer = models_of(&InitializeAnswer::deserialize(initialize_answer()).unwrap());
    let models = answer.value().unwrap();
    assert_eq!(
        models[0].efforts, EFFORTS,
        "it says it takes effort and names no levels: the command line's own"
    );
    assert!(models[1].efforts.is_empty(), "it does not take effort");
    assert_eq!(models[2].efforts, ["low", "high"], "the levels it names");
}

#[test]
fn an_answer_without_models_or_a_refusal_is_unknown_never_empty() {
    for answer in [
        json!({"type": "control_response", "response": {"subtype": "error", "request_id": "ai6-models"}}),
        json!({"type": "control_response", "response": {"subtype": "success", "response": {"commands": []}}}),
    ] {
        let models = models_of(&InitializeAnswer::deserialize(answer).unwrap());
        assert!(
            matches!(&models, Answer::Unknown { reason } if !reason.is_empty()),
            "{models:?}"
        );
    }
}

#[test]
fn what_the_command_line_takes_is_known_and_what_claude_code_has_no_such_thing_as_is_declared()
{
    let options = start_options_of(Answer::unknown("it did not answer"));
    assert!(
        matches!(&options.models, Answer::Unknown { reason } if reason == "it did not answer")
    );
    let efforts: Vec<_> = options
        .efforts
        .value()
        .unwrap()
        .iter()
        .map(|choice| choice.id.as_str())
        .collect();
    assert_eq!(efforts, ["low", "medium", "high", "xhigh", "max"]);
    let modes: Vec<_> = options
        .modes
        .value()
        .unwrap()
        .iter()
        .map(|choice| choice.id.as_str())
        .collect();
    assert_eq!(modes, ["manual", "accept_edits", "auto", "plan", "bypass"]);
    assert_eq!(options.config, Answer::NotSupported);
    assert_eq!(options.sessions, Answer::NotSupported);
}

#[test]
fn a_claude_code_that_cannot_run_has_unknown_models_and_the_rest_as_declared() {
    let config = ClaudeConfig {
        executable: "ai6-no-such-claude".to_owned(),
        ..ClaudeConfig::default()
    };
    let options = ClaudeHandler::try_from(config)
        .unwrap()
        .start_options(BTreeMap::new())
        .unwrap();
    assert!(
        matches!(options.models, Answer::Unknown { .. }),
        "{options:?}"
    );
    assert!(options.efforts.is_known() && options.modes.is_known());
    assert_eq!(options.sessions, Answer::NotSupported);
}

/// Against the real Claude Code on this machine, with no login and no network: the harness
/// answers `initialize` before any turn. Run with `AI6_TEST_LIVE_HARNESSES=1`.
#[test]
#[ignore = "needs Claude Code installed; set AI6_TEST_LIVE_HARNESSES=1 and run with --ignored"]
fn live_claude_code_lists_models_with_no_login_and_no_turn() {
    assert!(
        std::env::var_os("AI6_TEST_LIVE_HARNESSES").is_some(),
        "set AI6_TEST_LIVE_HARNESSES=1"
    );
    let home = tempfile::tempdir().unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    let environment = BTreeMap::from([
        ("PATH".to_owned(), path),
        (
            "SYSTEMROOT".to_owned(),
            std::env::var("SYSTEMROOT").unwrap_or_default(),
        ),
        ("HOME".to_owned(), home.path().display().to_string()),
        ("USERPROFILE".to_owned(), home.path().display().to_string()),
        ("APPDATA".to_owned(), home.path().display().to_string()),
        ("LOCALAPPDATA".to_owned(), home.path().display().to_string()),
        (
            "CLAUDE_CONFIG_DIR".to_owned(),
            home.path().join(".claude").display().to_string(),
        ),
        ("ANTHROPIC_API_KEY".to_owned(), "dummy-not-a-key".to_owned()),
        (
            "ANTHROPIC_BASE_URL".to_owned(),
            "http://127.0.0.1:9".to_owned(),
        ),
    ]);
    let handler = ClaudeHandler::try_from(ClaudeConfig::default()).unwrap();
    let options = handler.start_options(environment).unwrap();
    let models = options
        .models
        .value()
        .unwrap_or_else(|| panic!("{options:?}"));
    assert!(models.iter().any(|model| model.id == "opus"), "{options:?}");
}
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct ProcessTerminal {
    specs: Arc<Mutex<Vec<Spec>>>,
    /// The text of the `--append-system-prompt-file` each spawn named, read as it spawned:
    /// the Run removes the file when it ends.
    contexts: Arc<Mutex<Vec<Option<String>>>>,
    /// Keeps the output open after the child exits, as ConPTY does.
    keep_open: bool,
}

impl ProcessTerminal {
    fn new() -> Self {
        Self {
            specs: Arc::new(Mutex::new(Vec::new())),
            contexts: Arc::new(Mutex::new(Vec::new())),
            keep_open: false,
        }
    }

    fn kept_open() -> Self {
        Self {
            keep_open: true,
            ..Self::new()
        }
    }
}

/// A line the fake child writes that the fixture hands over although it is not JSON: the
/// harness's own diagnostics.
const FAKE_TEXT: &str = "fake-claude: ";

impl AgentTerminal for ProcessTerminal {
    fn spawn_private(
        &self,
        value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        self.spawn(value)
    }

    fn spawn(
        &self,
        value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        let spec = Spec::from_value(value).map_err(internal)?;
        self.specs.lock().unwrap().push(spec.clone());
        let file = spec
            .argv
            .iter()
            .position(|argument| argument == "--append-system-prompt-file")
            .map(|at| std::fs::read_to_string(&spec.argv[at + 1]).unwrap());
        self.contexts.lock().unwrap().push(file);

        let mut child = Command::new(std::env::current_exe().map_err(internal)?)
            .args(["--exact", "tests::fake_claude_child", "--nocapture"])
            .env("AI6_FAKE_CLAUDE_CHILD", "1")
            .envs(spec.env.unwrap_or_default())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(internal)?;
        let stdin = child.stdin.take().ok_or_else(|| {
            refuse(
                Status::GUATIAO_ERR_INTERNAL,
                "fake Claude stdin is unavailable",
            )
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            refuse(
                Status::GUATIAO_ERR_INTERNAL,
                "fake Claude stdout is unavailable",
            )
        })?;
        let (sender, receiver) = mpsc::channel();
        let held_open = self.keep_open.then(|| sender.clone());
        thread::spawn(move || forward_json_lines(stdout, sender));

        Ok(ProcessTerminalRun {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            receiver: Mutex::new(receiver),
            pending: Mutex::new(VecDeque::new()),
            _held_open: held_open,
        }
        .into_object())
    }
}

fn forward_json_lines(mut stdout: impl Read, sender: mpsc::Sender<Vec<u8>>) {
    let mut reader = BufReader::new(&mut stdout);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_)
                if serde_json::from_slice::<Value>(&line).is_ok()
                    || line.starts_with(FAKE_TEXT.as_bytes()) =>
            {
                if sender.send(line.clone()).is_err() {
                    return;
                }
            }
            Ok(_) => {}
        }
    }
}

struct ProcessTerminalRun {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    receiver: Mutex<Receiver<Vec<u8>>>,
    pending: Mutex<VecDeque<u8>>,
    _held_open: Option<mpsc::Sender<Vec<u8>>>,
}

impl TerminalRun for ProcessTerminalRun {
    fn pid(&self) -> i64 {
        i64::from(self.child.lock().unwrap().id())
    }

    fn read(&self, dst: &mut [u8], timeout_ms: i64) -> Result<i64, ProviderError> {
        let mut pending = self.pending.lock().unwrap();
        if pending.is_empty() {
            match self
                .receiver
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_millis(timeout_ms.max(0) as u64))
            {
                Ok(bytes) => pending.extend(bytes),
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(READ_TIMED_OUT),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(0),
            }
        }
        let count = dst.len().min(pending.len());
        for byte in &mut dst[..count] {
            *byte = pending
                .pop_front()
                .expect("count is bounded by pending bytes");
        }
        Ok(count as i64)
    }

    fn write(&self, data: &[u8]) -> Result<(), ProviderError> {
        self.stdin.lock().unwrap().write_all(data).map_err(internal)
    }

    fn resize(&self, _rows: i64, _cols: i64) -> Result<(), ProviderError> {
        Ok(())
    }

    fn kill(&self) -> Result<(), ProviderError> {
        let mut child = self.child.lock().unwrap();
        match child.kill() {
            Ok(()) => child.wait().map(|_| ()).map_err(internal),
            Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => Ok(()),
            Err(error) => Err(internal(error)),
        }
    }

    fn exit_status(&self, timeout_ms: i64) -> Result<ai6::guatiao::Value, ProviderError> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(0) as u64);
        loop {
            if let Some(status) = self.child.lock().unwrap().try_wait().map_err(internal)? {
                return ExitInfo {
                    running: false,
                    code: status.code().map(i64::from),
                    signal: None,
                }
                .to_value()
                .map_err(internal);
            }
            if Instant::now() >= deadline {
                return ExitInfo {
                    running: true,
                    ..ExitInfo::default()
                }
                .to_value()
                .map_err(internal);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn fake_claude_child() {
    if std::env::var_os("AI6_FAKE_CLAUDE_CHILD").is_none() {
        return;
    }
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    // Claude Code reads its first input before it writes anything (stream-json input); one
    // that cannot go on then says why and exits.
    if let Ok(code) = std::env::var("CLAUDE_FIXTURE_EXIT") {
        let mut first = String::new();
        std::io::stdin().lock().read_line(&mut first).unwrap();
        writeln!(stdout, "{FAKE_TEXT}Error: the stored login has expired").unwrap();
        stdout.flush().unwrap();
        std::process::exit(code.parse().unwrap());
    }
    let run_id = std::env::var("CLAUDE_FIXTURE_RUN_ID").unwrap();
    let mut initialized = false;
    for line in std::io::stdin().lock().lines() {
        let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if message["type"] == "control_request" {
            if message.pointer("/request/subtype") == Some(&json!("initialize")) {
                let answer = json!({"type": "control_response", "response": {
                    "subtype": "success", "request_id": message["request_id"],
                    "response": {}}});
                writeln!(stdout, "{answer}").unwrap();
                stdout.flush().unwrap();
            }
            continue;
        }
        if !std::mem::replace(&mut initialized, true) {
            writeln!(
                stdout,
                "{}",
                json!({"type":"system","subtype":"init","session_id":run_id})
            )
            .unwrap();
        }
        let Some(text) = message
            .pointer("/message/content/0/text")
            .and_then(Value::as_str)
        else {
            continue;
        };
        writeln!(
            stdout,
            "{}",
            json!({"type":"assistant","session_id":run_id,"message":{"content":[{"type":"text","text":text}]}})
        )
        .unwrap();
        writeln!(
            stdout,
            "{}",
            json!({"type":"result","session_id":run_id,"result":text})
        )
        .unwrap();
        stdout.flush().unwrap();
    }
}

fn read_to_completion(run: &Object<dyn AgentSession>) -> Vec<AgentEvent> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut events = Vec::new();
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if let Some(event) = run
            .next_event(remaining.as_millis().min(i64::MAX as u128) as i64)
            .unwrap()
        {
            let completed = event.kind == "completed";
            events.push(event);
            if completed {
                return events;
            }
        }
    }
    panic!("fake Claude did not complete the Run")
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

/// The environment Claude Code is started with for each lifetime the Station can ask for:
/// `short` and `long` set both lifetime variables, `off` disables the cache, `default` sets
/// none of them, and a value the Agent's own environment holds is kept.
#[test]
fn a_runs_launch_environment_carries_the_cache_lifetime_it_asked_for() {
    fn env_of(spec: &Spec) -> BTreeMap<String, String> {
        spec.env.clone().unwrap_or_default().into_iter().collect()
    }
    let ttl = |env: &BTreeMap<String, String>| {
        (
            env.get("CLAUDE_CODE_PROMPT_CACHE_TTL").cloned(),
            env.get("CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL").cloned(),
            env.get("DISABLE_PROMPT_CACHING").cloned(),
        )
    };
    let launch = |lifetime: CacheLifetime, own: &[(&str, &str)], resume: bool| {
        let terminal = ProcessTerminal::new();
        let run_id = RunId::try_new("claude-cache-session").unwrap();
        let mut environment =
            BTreeMap::from([("CLAUDE_FIXTURE_RUN_ID".to_owned(), run_id.to_string())]);
        for (name, value) in own {
            environment.insert((*name).to_owned(), (*value).to_owned());
        }
        let handler = ClaudeHandler::try_from(ClaudeConfig {
            executable: "claude-process-fixture".to_owned(),
            ..ClaudeConfig::default()
        })
        .unwrap();
        let working_directory = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let run = if resume {
            handler.resume(
                AgentResume {
                    mission_id: "mission-cache".parse().unwrap(),
                    run_id,
                    message: Some("again".to_owned()),
                    working_directory,
                    clearance: "field".to_owned(),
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
                    cache_lifetime: lifetime,
                },
                terminal.clone().into_object(),
            )
        } else {
            handler.start(
                AgentStart {
                    mission_id: "mission-cache".parse().unwrap(),
                    agent_id: "007".to_owned(),
                    prompt: "work".to_owned(),
                    initial_context: Vec::new(),
                    working_directory,
                    clearance: "field".to_owned(),
                    environment,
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
                    cache_lifetime: lifetime,
                },
                terminal.clone().into_object(),
            )
        }
        .unwrap();
        run.close().unwrap();
        let specs = terminal.specs.lock().unwrap();
        env_of(&specs[0])
    };
    let five = Some("5m".to_owned());
    let hour = Some("1h".to_owned());
    assert_eq!(
        ttl(&launch(CacheLifetime::Short, &[], false)),
        (five.clone(), five.clone(), None),
        "a Mission, a Sleeper window and a review ask for the short cache"
    );
    assert_eq!(
        ttl(&launch(CacheLifetime::Long, &[], true)),
        (hour.clone(), hour.clone(), None),
        "a resumed Run asks again"
    );
    assert_eq!(
        ttl(&launch(CacheLifetime::Off, &[], false)),
        (None, None, Some("1".to_owned()))
    );
    assert_eq!(
        ttl(&launch(CacheLifetime::Default, &[], false)),
        (None, None, None),
        "the harness's own choice: nothing is set"
    );
    assert_eq!(
        ttl(&launch(
            CacheLifetime::Short,
            &[("CLAUDE_CODE_PROMPT_CACHE_TTL", "1h")],
            false
        )),
        (hour, five, None),
        "the Agent's own environment wins"
    );
}

/// Moneypenny's harness is started with the long cache, as the Station asks for her.
#[test]
fn an_assistants_launch_environment_carries_the_long_cache() {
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
                prompt: "Which Stations are busy?".to_owned(),
                initial_context: vec!["You are Moneypenny.".to_owned()],
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                clearance: "desk".to_owned(),
                environment: assistant_environment(),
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
                cache_lifetime: CacheLifetime::Long,
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    read_to_completion(&started);
    started.close().unwrap();
    let specs = terminal.specs.lock().unwrap();
    let env: BTreeMap<String, String> = specs[0]
        .env
        .clone()
        .unwrap_or_default()
        .into_iter()
        .collect();
    for name in [
        "CLAUDE_CODE_PROMPT_CACHE_TTL",
        "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL",
    ] {
        assert_eq!(env.get(name).map(String::as_str), Some("1h"), "{name}");
    }
}

/// Each kind of Run is launched with the lifetime the `cache` record's defaults give its kind:
/// a Mission, a Sleeper window and a review the 5-minute cache, Moneypenny the 1-hour one. One
/// `ARGV_DUMP` line per kind carries the command line and environment Claude Code gets (secrets
/// redacted), so a stand-in capture can start the same program and read what it writes.
#[test]
fn each_kind_of_run_launches_with_the_cache_lifetime_its_kind_asks_for() {
    use ai6::directorates::m::cache::{CacheKind, CacheRecord};
    let record = CacheRecord::default();
    let kinds: [(&str, CacheKind, bool, bool, &str); 5] = [
        ("mission", CacheKind::Mission, false, false, "5m"),
        ("sleeper", CacheKind::Sleeper, false, false, "5m"),
        ("review", CacheKind::Review, true, false, "5m"),
        ("assistant", CacheKind::Assistant, false, true, "1h"),
        ("charge-events-only", CacheKind::Charge, false, false, "5m"),
    ];
    for (name, kind, answer_only, assistant, ttl) in kinds {
        let lifetime = record.lifetime(kind, None);
        let (executable, mut environment) = if assistant {
            ("claude-assistant-fixture", assistant_environment())
        } else {
            ("claude-field-fixture", cable_environment())
        };
        environment.insert("CLAUDE_FIXTURE_RUN_ID".to_owned(), format!("dump-{name}"));
        let terminal = ProcessTerminal::new();
        let handler = ClaudeHandler::try_from(ClaudeConfig {
            executable: executable.to_owned(),
            ..ClaudeConfig::default()
        })
        .unwrap();
        let started = handler
            .start(
                AgentStart {
                    mission_id: "mission-dump".parse().unwrap(),
                    agent_id: "007".to_owned(),
                    prompt: "work".to_owned(),
                    initial_context: vec!["CONTEXT".to_owned()],
                    working_directory: std::env::current_dir()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    clearance: if assistant { "desk" } else { "field" }.to_owned(),
                    environment,
                    model: None,
                    effort: None,
                    max_cost_micro_usd: None,
                    project_settings: false,
                    project_mcp: false,
                    answer_only,
                    assistant: assistant.then(AssistantMode::moneypenny),
                    overlays: Default::default(),
                    loadout: Default::default(),
                    web: Default::default(),
                    ledger: None,
                    cache_lifetime: lifetime,
                },
                terminal.clone().into_object(),
            )
            .unwrap();
        read_to_completion(&started);
        started.close().unwrap();
        let specs = terminal.specs.lock().unwrap();
        let spec = &specs[0];
        let environment: BTreeMap<String, String> = spec
            .env
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|(name, value)| {
                let secret = name.contains("TOKEN") || name.contains("KEY");
                (name, if secret { "redacted".to_owned() } else { value })
            })
            .collect();
        for variable in [
            "CLAUDE_CODE_PROMPT_CACHE_TTL",
            "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL",
        ] {
            assert_eq!(
                environment.get(variable).map(String::as_str),
                Some(ttl),
                "{name}: {variable}"
            );
        }
        println!(
            "ARGV_DUMP {}",
            json!({"kind": name, "argv": spec.argv, "env": environment})
        );
    }
}

/// A model, effort or context starting with `-` stays the value of its own option.
#[test]
fn launch_option_values_are_never_read_as_options() {
    let mut argv = Vec::new();
    add_launch_options(
        &mut argv,
        Some("--dangerously-skip-permissions"),
        Some("-p"),
    );
    assert_eq!(
        argv,
        ["--model=--dangerously-skip-permissions", "--effort=-p"]
    );
}

/// A standing context of 40 KB, as a charge's logbook makes one, stays out of the command
/// line (Windows refuses one over 32,767 characters, os error 206): the argument names a file
/// that holds all of it, nobody but the owner may read it, and it is gone with the Run.
#[test]
fn a_large_context_reaches_claude_through_a_private_file_not_the_command_line() {
    let big = "- 1700000000 failed: the turn did not end\n".repeat(1000);
    assert!(big.len() > 40_000);
    let mut argv = Vec::new();
    let private = add_context(&mut argv, &["standing".to_owned(), big.clone()], None)
        .unwrap()
        .expect("a context makes a file");
    let length: usize = argv.iter().map(|argument| argument.len() + 1).sum();
    assert!(length < 1024, "{length} characters: {argv:?}");
    assert_eq!(argv[0], "--append-system-prompt-file");
    let path = std::path::PathBuf::from(&argv[1]);
    assert!(path.starts_with(private.path()));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("standing\n\n{big}")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| {
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777
        };
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(private.path()), 0o700);
    }
    drop(private);
    assert!(!path.exists(), "removed with the Run");
    let mut none = Vec::new();
    assert!(add_context(&mut none, &[], None).unwrap().is_none());
    assert!(none.is_empty());
}

/// Her default network is `denied`: no web tool is offered, and the harness says it can be
/// kept to AI6's tools.
#[test]
fn her_default_network_offers_no_web_tool() {
    let mode = AssistantMode::moneypenny();
    assert_eq!(mode.network.policy, ai6::NetworkPolicy::Denied);
    let tools = offered_tools(&mode);
    assert!(
        !tools.contains(&"WebFetch") && !tools.contains(&"WebSearch"),
        "{tools:?}"
    );
    let handler = ClaudeHandler::try_from(ClaudeConfig::default()).unwrap();
    assert_eq!(handler.assistant_network().unwrap(), None);
}

/// An assistant's harness makes no connection but the model's and its MCP servers': the
/// nonessential-traffic switch is set, an operator's own value for it wins, and a Run that
/// is not an assistant keeps Claude Code's default.
#[test]
fn an_assistants_harness_turns_off_nonessential_traffic() {
    let mode = AssistantMode::moneypenny();
    let plain = BTreeMap::new();
    let set = harness_environment(&plain, true, Some(&mode));
    assert_eq!(
        set.get(DISABLE_NONESSENTIAL_TRAFFIC_ENV)
            .map(String::as_str),
        Some("1")
    );
    let mut own = BTreeMap::new();
    own.insert(DISABLE_NONESSENTIAL_TRAFFIC_ENV.to_owned(), String::new());
    assert_eq!(
        harness_environment(&own, true, Some(&mode))
            .get(DISABLE_NONESSENTIAL_TRAFFIC_ENV)
            .map(String::as_str),
        Some("")
    );
    assert_eq!(
        harness_environment(&plain, false, None).get(DISABLE_NONESSENTIAL_TRAFFIC_ENV),
        None
    );
    assert_eq!(
        harness_environment(&plain, true, None).get(DISABLE_NONESSENTIAL_TRAFFIC_ENV),
        None
    );
}

/// The Run's file holds the context and the assistant mode's file, in that order, and the
/// command line names one file only.
#[test]
fn the_assistants_context_file_joins_the_standing_context_in_one_file() {
    let directory = tempfile::tempdir().unwrap();
    let theirs = directory.path().join("assistant.md");
    std::fs::write(&theirs, "her notes").unwrap();
    let mode = AssistantMode {
        context_file: Some(theirs.to_string_lossy().into_owned()),
        ..AssistantMode::moneypenny()
    };
    let mut argv = Vec::new();
    let private = add_context(&mut argv, &["standing".to_owned()], Some(&mode))
        .unwrap()
        .unwrap();
    assert_eq!(argv.len(), 2, "{argv:?}");
    assert_eq!(
        std::fs::read_to_string(&argv[1]).unwrap(),
        "standing\n\nher notes"
    );
    drop(private);
    let missing = AssistantMode {
        context_file: Some(
            directory
                .path()
                .join("gone.md")
                .to_string_lossy()
                .into_owned(),
        ),
        ..AssistantMode::moneypenny()
    };
    assert!(add_context(&mut Vec::new(), &[], Some(&missing)).is_err());
}

/// A terminal whose Claude Code answers `initialize` as the real one does, with no message
/// written, and then writes `input`, so a stream is read once the driver waits for it.
struct ResumeTerminal {
    spec: Arc<Mutex<Option<Spec>>>,
    input: Vec<u8>,
    after_clear: &'static str,
    writes: Arc<Mutex<Vec<u8>>>,
}

impl AgentTerminal for ResumeTerminal {
    fn spawn_private(
        &self,
        value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        self.spawn(value)
    }

    fn spawn(
        &self,
        value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        *self.spec.lock().unwrap() = Some(Spec::from_value(value).map_err(internal)?);
        let mut run = ResumeTerminalRun::new(self.input.clone(), self.writes.clone(), false);
        run.after_clear = self.after_clear;
        Ok(run.into_object())
    }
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

/// Like [`ResumeTerminal`], with the stream held back until `hold` is cleared.
struct HeldTerminal {
    spec: Arc<Mutex<Option<Spec>>>,
    input: Vec<u8>,
    writes: Arc<Mutex<Vec<u8>>>,
    hold: Arc<AtomicBool>,
}

impl AgentTerminal for HeldTerminal {
    fn spawn_private(
        &self,
        value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        self.spawn(value)
    }

    fn spawn(
        &self,
        value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        *self.spec.lock().unwrap() = Some(Spec::from_value(value).map_err(internal)?);
        let mut run = ResumeTerminalRun::new(self.input.clone(), self.writes.clone(), false);
        run.hold = self.hold.clone();
        Ok(run.into_object())
    }
}

struct Script {
    answers: VecDeque<u8>,
    output: VecDeque<u8>,
    released: bool,
    clear_replied: bool,
}

struct ResumeTerminalRun {
    script: Mutex<Script>,
    arrived: Condvar,
    stream: Vec<u8>,
    after_clear: &'static str,
    writes: Arc<Mutex<Vec<u8>>>,
    eof: bool,
    /// While set, the stream is not read: only the answers to what was written.
    hold: Arc<AtomicBool>,
    /// The version Claude Code's answer to `initialize` reports.
    version: Option<String>,
    /// Claude Code never answers `initialize`.
    mute: bool,
}

impl ResumeTerminalRun {
    fn new(stream: Vec<u8>, writes: Arc<Mutex<Vec<u8>>>, eof: bool) -> Self {
        Self {
            script: Mutex::new(Script {
                answers: VecDeque::new(),
                output: VecDeque::new(),
                released: false,
                clear_replied: false,
            }),
            arrived: Condvar::new(),
            stream,
            after_clear: "",
            writes,
            eof,
            hold: Arc::new(AtomicBool::new(false)),
            version: None,
            mute: false,
        }
    }
}

impl TerminalRun for ResumeTerminalRun {
    fn pid(&self) -> i64 {
        7
    }

    fn read(&self, dst: &mut [u8], timeout_ms: i64) -> Result<i64, ProviderError> {
        let mut script = self.script.lock().unwrap();
        let held = |script: &Script| {
            script.answers.is_empty()
                && (script.output.is_empty() || self.hold.load(Ordering::Acquire))
        };
        if held(&script) {
            // Short waits, so a stream let go of is read at once.
            let wait = Duration::from_millis(timeout_ms.clamp(0, 20) as u64);
            script = self.arrived.wait_timeout(script, wait).unwrap().0;
        }
        if held(&script) {
            return Ok(if self.eof && script.released && script.output.is_empty() {
                0
            } else {
                READ_TIMED_OUT
            });
        }
        let from_answers = !script.answers.is_empty();
        let source = if from_answers {
            &mut script.answers
        } else {
            &mut script.output
        };
        let count = dst.len().min(source.len());
        for byte in &mut dst[..count] {
            *byte = source.pop_front().unwrap();
        }
        Ok(count as i64)
    }

    fn write(&self, data: &[u8]) -> Result<(), ProviderError> {
        self.writes.lock().unwrap().extend_from_slice(data);
        if self.mute {
            return Ok(());
        }
        for line in data.split(|byte| *byte == b'\n') {
            let Ok(message) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            if message["type"] == "user"
                && message
                    .pointer("/message/content/0/text")
                    .and_then(Value::as_str)
                    == Some("/clear")
            {
                let mut script = self.script.lock().unwrap();
                if !script.clear_replied {
                    script.clear_replied = true;
                    script.output.extend(self.after_clear.bytes());
                    self.arrived.notify_all();
                }
            }
            if message["type"] != "control_request"
                || message.pointer("/request/subtype") != Some(&json!("initialize"))
            {
                continue;
            }
            let mut script = self.script.lock().unwrap();
            let answer = json!({"type": "control_response", "response": {
                "subtype": "success", "request_id": message["request_id"],
                "response": {"claude_code_version": self.version}}});
            script.answers.extend(format!("{answer}\n").into_bytes());
            if !script.released {
                script.released = true;
                script.output.extend(self.stream.iter().copied());
            }
            self.arrived.notify_all();
        }
        Ok(())
    }

    fn resize(&self, _rows: i64, _cols: i64) -> Result<(), ProviderError> {
        Ok(())
    }

    fn kill(&self) -> Result<(), ProviderError> {
        Ok(())
    }

    fn exit_status(&self, _timeout_ms: i64) -> Result<ai6::guatiao::Value, ProviderError> {
        Err(refuse(
            Status::GUATIAO_ERR_INTERNAL,
            "unused in resume test",
        ))
    }
}

/// Claude Code, started with the settings of a Run that is not gated, on `terminal`.
fn open_on(terminal: impl AgentTerminal + 'static, allowed: Option<Allowed>) -> ClaudeRun {
    let config = ClaudeConfig::default();
    open(Opening {
        config: &config,
        terminal: terminal.into_object(),
        flags: Vec::new(),
        cwd: "/work",
        environment: BTreeMap::new(),
        session: SessionStart::Chosen,
        expected_run_id: None,
        restricted: allowed,
        private: None,
        minimum_version: None,
        loadout: RunLoadout::default(),
    })
    .unwrap()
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

/// A Run that reads `input` after its start, restricted to what `allowed` names.
fn restricted_run(input: Vec<u8>, allowed: Option<Allowed>) -> ClaudeRun {
    open_on(
        ResumeTerminal {
            spec: Arc::new(Mutex::new(None)),
            input,
            after_clear: "",
            writes: Arc::new(Mutex::new(Vec::new())),
        },
        allowed,
    )
}

/// A terminal whose Claude Code reports `version` and writes what it is sent to `writes`.
struct VersionedTerminal {
    version: Option<&'static str>,
    writes: Arc<Mutex<Vec<u8>>>,
}

impl AgentTerminal for VersionedTerminal {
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
        let mut run = ResumeTerminalRun::new(Vec::new(), self.writes.clone(), false);
        run.version = self.version.map(str::to_owned);
        Ok(run.into_object())
    }
}

fn start_request(prompt: &str, minimum: Option<&str>) -> AgentStart {
    let mut environment = BTreeMap::new();
    if let Some(minimum) = minimum {
        environment.insert(
            THEATER_PLUGIN_MIN_VERSION_ENV.to_owned(),
            minimum.to_owned(),
        );
    }
    AgentStart {
        mission_id: "mission-42".parse().unwrap(),
        agent_id: "007".to_owned(),
        prompt: prompt.to_owned(),
        initial_context: Vec::new(),
        working_directory: "/work".to_owned(),
        clearance: "field".to_owned(),
        environment,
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
    }
}

/// A start's outcome and the bytes Claude Code was sent.
type Started = (
    Result<Object<dyn ai6::AgentSession>, ProviderError>,
    Arc<Mutex<Vec<u8>>>,
);

fn start_on(version: Option<&'static str>, request: AgentStart) -> Started {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let started = handler.start(
        request,
        VersionedTerminal {
            version,
            writes: writes.clone(),
        }
        .into_object(),
    );
    (started, writes)
}

/// What Claude Code was sent so far, after giving the driver's writer a moment.
fn written(writes: &Arc<Mutex<Vec<u8>>>) -> String {
    std::thread::sleep(Duration::from_millis(300));
    String::from_utf8_lossy(&writes.lock().unwrap()).into_owned()
}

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
fn a_rejected_rate_limit_event_becomes_a_limit_with_its_reset_time() {
    let value = json!({
        "type": "rate_limit_event",
        "session_id": "claude-session-7",
        "rate_limit_info": {
            "status": "rejected",
            "resetsAt": 1_790_000_000,
            "rateLimitType": "five_hour"
        }
    });
    let event = decoded(&value, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    let limit = event.limit.expect("a limit");
    assert_eq!(limit.resets_at, Some(1_790_000_000));
    assert_eq!(limit.bucket.as_deref(), Some("five_hour"));
    assert_eq!(limit.kind, Some(LimitKind::UsageQuota));
    assert_eq!(limit.continuable, Some(true));
    assert!(limit.can_continue());
}

#[test]
fn a_limit_carries_the_kind_claude_code_names_or_its_words_say() {
    let overage = json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "rejected", "rateLimitType": "overage" }
    });
    let limit = decoded(&overage, b"{}".to_vec()).unwrap().limit.unwrap();
    assert_eq!(limit.kind, Some(LimitKind::Credit));
    assert_eq!(limit.continuable, Some(true));

    let result = |text: &str, status: Option<i64>| {
        let mut value = json!({ "type": "result", "is_error": true, "result": text });
        if let Some(status) = status {
            value["api_error_status"] = json!(status);
        }
        decoded(&value, b"{}".to_vec()).unwrap().limit.unwrap()
    };
    let quota = result("Claude AI usage limit reached|1790000000", None);
    assert_eq!(quota.kind, Some(LimitKind::UsageQuota));
    assert_eq!(quota.continuable, Some(true));
    assert_eq!(quota.resets_at, Some(1_790_000_000));
    let rate = result("API Error: Request rejected (429)", Some(429));
    assert_eq!(rate.kind, Some(LimitKind::RateLimit));
    assert!(rate.can_continue());
    let window = result(
        "API Error: 429 prompt is too long for the context window",
        Some(429),
    );
    assert_eq!(window.kind, Some(LimitKind::ContextWindow));
    assert_eq!(window.continuable, Some(false));
    assert!(!window.can_continue());
}

#[test]
fn every_rate_limit_event_reports_its_window_as_quota() {
    let rejected = json!({
        "type": "rate_limit_event",
        "session_id": "claude-session-7",
        "rate_limit_info": {
            "status": "rejected",
            "resetsAt": 1_790_000_000,
            "rateLimitType": "five_hour"
        }
    });
    let rejected = quota_of(&rejected);
    assert_eq!(rejected[0].id, "five_hour");
    assert_eq!(UsageReport::fraction_permille(&rejected[0]), None);
    assert_eq!(rejected[0].status, BucketStatus::Exhausted);
    assert_eq!(
        rejected[0].refill,
        Refill::FixedWindow {
            length: None,
            resets_at: Some(1_790_000_000)
        }
    );
    let warning = json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "allowed_warning", "resetsAt": 1_790_000_000 }
    });
    let quota = quota_of(&warning);
    assert_eq!(quota[0].id, "unknown");
    assert_eq!(quota[0].status, BucketStatus::Warning);
    // `utilization` is in the SDK's published SDKRateLimitInfo type; only a fraction is
    // taken, since its scale is not documented there.
    let measured = json!({
        "type": "rate_limit_event",
        "rate_limit_info": {
            "status": "allowed",
            "rateLimitType": "seven_day",
            "utilization": 0.25
        }
    });
    assert_eq!(
        UsageReport::fraction_permille(&quota_of(&measured)[0]),
        Some(250)
    );
    let percent = json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "allowed", "utilization": 25 }
    });
    assert_eq!(UsageReport::fraction_permille(&quota_of(&percent)[0]), None);
    let result = json!({ "type": "result", "result": "done" });
    assert!(quota_of(&result).is_empty());
}

fn quota_of(value: &Value) -> Vec<Bucket> {
    decoded(value, b"{}".to_vec())
        .unwrap()
        .report
        .map(|report| report.buckets)
        .unwrap_or_default()
}

fn spend_of(value: &Value) -> Option<Spend> {
    decoded(value, b"{}".to_vec())?.report?.spend
}

#[test]
fn an_allowed_rate_limit_event_is_not_a_limit() {
    let value = json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "allowed_warning", "resetsAt": 1_790_000_000 }
    });
    let event = decoded(&value, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "rate_limit_event");
    assert_eq!(event.limit, None);
}

#[test]
fn a_usage_limit_result_carries_the_reset_time_after_the_pipe() {
    for (reset, expected) in [
        ("1790000000", 1_790_000_000),
        ("1790000000000", 1_790_000_000),
    ] {
        let value = json!({
            "type": "result",
            "is_error": true,
            "result": format!("Claude AI usage limit reached|{reset}")
        });
        let event = decoded(&value, b"{}".to_vec()).unwrap();
        assert_eq!(
            event.kind, LIMIT_EVENT,
            "not completed: the Run did not finish"
        );
        assert_eq!(event.limit.unwrap().resets_at, Some(expected));
        assert!(event.text.unwrap().contains("usage limit reached"));
    }
}

#[test]
fn a_limit_without_a_parsable_reset_time_still_parks_the_run() {
    let value = json!({
        "type": "result",
        "is_error": true,
        "result": "5-hour limit reached \u{2219} resets 3pm"
    });
    let limit = decoded(&value, b"{}".to_vec()).unwrap().limit.unwrap();
    assert_eq!(limit.resets_at, None);
    assert_eq!(limit.bucket.as_deref(), Some("five_hour"));
}

/// As Claude Code 2.1.316 reports a 429 from a LiteLLM gateway, past its retries.
#[test]
fn a_gateway_refusing_for_quota_is_a_limit_with_no_reset_time() {
    let (limit, text) = decode_limit(&serde_json::json!({
        "type": "result",
        "subtype": "success",
        "is_error": true,
        "api_error_status": 429,
        "terminal_reason": "api_error",
        "result": "API Error: Request rejected (429) · litellm.RateLimitError: GeminiException \
                       - quota exceeded. Received Model Group=gemini-free",
    }))
    .expect("a limit");
    assert_eq!(limit.resets_at, None);
    assert_eq!(limit.retry_after, None);
    assert!(text.unwrap().contains("Request rejected (429)"));
    assert!(
        decode_limit(&serde_json::json!({
            "type": "result",
            "is_error": true,
            "api_error_status": 500,
            "result": "API Error: 500 upstream",
        }))
        .is_none(),
        "another status is no limit"
    );
}

/// A payment refusal is a credit limit that another account may meet, and a conversation too long for the model is
/// the limit that follows the work, which no account gets past.
#[test]
fn a_payment_refusal_and_a_prompt_too_long_are_limits_of_their_own_kind() {
    let (credit, _) = decode_limit(&json!({
        "type": "result",
        "is_error": true,
        "api_error_status": 402,
        "result": "API Error: 402 payment required",
    }))
    .expect("a 402 is a limit");
    assert_eq!(credit.kind, Some(LimitKind::Credit));
    assert!(credit.can_continue(), "another account may have credit");
    let too_long = decoded(
        &json!({
            "type": "result",
            "subtype": "error_during_execution",
            "is_error": true,
            "terminal_reason": "prompt_too_long",
            "result": "Prompt is too long",
        }),
        b"{}".to_vec(),
    )
    .unwrap();
    assert_eq!(too_long.kind, LIMIT_EVENT);
    let window = too_long.limit.expect("a limit");
    assert_eq!(window.kind, Some(LimitKind::ContextWindow));
    assert!(
        !window.can_continue(),
        "a longer wait or another account does not help"
    );
}

fn failed_result() -> Value {
    failed_with(401)
}

fn failed_with(status: u64) -> Value {
    json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "api_error_status": status, "result": format!("API Error: {status}")})
}

fn shared_with_plugin(plugin: bool) -> Arc<Shared> {
    let shared = Arc::new(Shared::new(None, None, Arc::new(Link::default())));
    shared.holds_failures.store(plugin, Ordering::Release);
    shared
}

fn feed(shared: &Shared, value: &Value) {
    let line = read_line(value);
    shared.line(&line, || coqui_acp_claude::limit_of_line(value), || None);
}

fn kinds(shared: &Shared) -> Vec<String> {
    shared
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|event| event.kind.clone())
        .collect()
}

/// With the plugin on, the reason a turn failed arrives after its `result` line; a limit the plugin states makes
/// the turn a limit, and any other reason leaves the failure the line said.
#[test]
fn a_turn_that_failed_is_a_limit_when_the_plugin_says_so_and_a_failure_when_it_does_not() {
    let shared = shared_with_plugin(true);
    feed(&shared, &failed_result());
    assert!(kinds(&shared).is_empty(), "held for the plugin's word");
    let mut hit = LimitHit::new(0);
    hit.kind = Some(LimitKind::Unclassified);
    shared.tell(ClaudeEvent::TurnEnd(TurnEnd::Limited(hit)));
    let events: Vec<_> = shared.events.lock().unwrap().drain(..).collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].kind, LIMIT_EVENT);
    assert_eq!(
        events[0].limit.as_ref().and_then(|hit| hit.kind.clone()),
        Some(LimitKind::Unclassified)
    );
    assert!(
        events[0]
            .text
            .as_deref()
            .is_some_and(|text| text.contains("API Error: 401")),
        "the line's words stay: {:?}",
        events[0].text
    );
    // No reason that is a limit: the failure the line said.
    feed(&shared, &failed_result());
    shared.tell(ClaudeEvent::TurnEnd(TurnEnd::Failed("x".to_owned())));
    assert_eq!(kinds(&shared), ["failed"]);
    // A Claude Code that exits before the plugin answers still reports the turn.
    shared.events.lock().unwrap().clear();
    feed(&shared, &failed_result());
    shared.tell(ClaudeEvent::Exited("exit 1".to_owned()));
    assert_eq!(kinds(&shared), ["failed", "failed"]);
    // Without the plugin nothing is held.
    let plain = shared_with_plugin(false);
    feed(&plain, &failed_result());
    assert_eq!(kinds(&plain), ["failed"]);
}

/// A report is advice: anything that can read the listener's token can post one. A `billing_error` posted before a
/// real 5xx is no credit limit, since the turn's own result line bears out no such status.
#[test]
fn a_forged_limit_report_does_not_turn_a_server_error_into_a_limit() {
    let shared = shared_with_plugin(true);
    feed(&shared, &failed_with(500));
    let mut forged = LimitHit::new(0);
    forged.kind = Some(LimitKind::Credit);
    shared.tell(ClaudeEvent::TurnEnd(TurnEnd::Limited(forged)));
    let events: Vec<_> = shared.events.lock().unwrap().drain(..).collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].kind, "failed", "no credit limit: {events:?}");
    assert!(events[0].limit.is_none());
}

/// Reports are replaced by the newer, so the queue holds one per turn however many are posted.
#[test]
fn the_facts_queue_holds_the_newest_report_and_only_one() {
    let shared = shared_with_plugin(true);
    for agent in ["first", "second", "third"] {
        shared.tell(ClaudeEvent::TurnMeta(BTreeMap::from([(
            "claude:subagents".to_owned(),
            json!([{"agent_id": agent}]),
        )])));
    }
    let events: Vec<_> = shared.events.lock().unwrap().drain(..).collect();
    assert_eq!(events.len(), 1, "{events:?}");
    let facts = ai6::TurnFacts::of(&events[0]).unwrap();
    assert_eq!(facts.subagents[0].agent_id.as_deref(), Some("third"));
}

/// A Run placed on a Theater runs away from the listener: the plugin stays off and the Run says so.
#[test]
fn the_hook_plugin_stays_off_for_a_run_placed_on_a_theater() {
    let placed = BTreeMap::from([("AI6_THEATER_MCP_URL".to_owned(), "x".to_owned())]);
    assert!(on_a_theater(&placed));
    assert!(!on_a_theater(&BTreeMap::from([(
        "PATH".to_owned(),
        "/bin".to_owned()
    )])));
}

/// The facts the plugin reports of a turn reach the Run as an event, whole each time.
#[test]
fn the_facts_of_a_turn_reach_the_run_as_an_event() {
    let shared = shared_with_plugin(true);
    let meta = BTreeMap::from([
        (
            "claude:subagents".to_owned(),
            json!([{"agent_id": "a1", "agent_type": "explore"}]),
        ),
        (
            "claude:compactions".to_owned(),
            json!([{"trigger": "auto"}]),
        ),
    ]);
    shared.tell(ClaudeEvent::TurnMeta(meta));
    shared.tell(ClaudeEvent::TurnMeta(BTreeMap::new()));
    let events: Vec<_> = shared.events.lock().unwrap().drain(..).collect();
    assert_eq!(events.len(), 1, "an empty report says nothing: {events:?}");
    let facts = ai6::TurnFacts::of(&events[0]).expect("a facts event");
    assert_eq!(facts.subagents[0].agent_type.as_deref(), Some("explore"));
    assert_eq!(facts.compactions[0].trigger.as_deref(), Some("auto"));
}

#[test]
fn the_hook_plugin_is_off_by_default_and_turning_it_on_is_a_weakening() {
    let handler = |text: &str| ClaudeHandler::try_from(config(text)).unwrap();
    assert!(!ClaudeConfig::default().hook_plugin);
    assert!(handler("").weakenings().unwrap().is_empty());
    let on = handler("hook_plugin = true").weakenings().unwrap();
    assert_eq!(on.len(), 1, "{on:?}");
    assert_eq!(on[0].path, "hook_plugin", "{on:?}");
}

/// Claude Code reports each retry of a gateway's refusal as `system`/`api_retry`; a token-cap
/// refusal ends the turn at the first one, and a transient error is left to its retries.
#[test]
fn a_token_cap_refusal_in_a_retry_fails_the_turn_once_with_the_gateways_words() {
    let words = "400 Request rejected: Current cap is 300000 tokens";
    let capped = json!({
        "type": "system",
        "subtype": "api_retry",
        "attempt": 10,
        "max_retries": 300,
        "error_status": 400,
        "error": words,
    });
    let event = decoded(&capped, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(event.text.as_deref(), Some(words));

    let transient = json!({
        "type": "system",
        "subtype": "api_retry",
        "attempt": 1,
        "max_retries": 300,
        "error_status": 529,
        "error": "overloaded",
    });
    assert_eq!(decoded(&transient, b"{}".to_vec()).unwrap().kind, "system");
}

#[test]
fn an_ordinary_error_result_is_not_mistaken_for_a_limit() {
    let value = json!({
        "type": "result",
        "is_error": true,
        "result": "Tool call failed"
    });
    let event = decoded(&value, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(event.text.as_deref(), Some("Tool call failed"));
    assert_eq!(event.limit, None);
}

/// As Claude Code 2.1.316 writes them. One that never logged in reaches no model and still
/// says `success`; an interrupted turn has no `result` at all, only `errors`.
#[test]
fn a_result_reporting_an_error_does_not_complete_the_turn() {
    let not_logged_in = json!({
        "type": "result",
        "subtype": "success",
        "is_error": true,
        "result": "Not logged in \u{b7} Please run /login",
        "stop_reason": "stop_sequence",
        "terminal_reason": "api_error",
        "session_id": "c75d9e6e-f5fe-45d2-b05d-f2c88f0d132b",
        "total_cost_usd": 0,
    });
    let event = decoded(&not_logged_in, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(
        event.text.as_deref(),
        Some("Not logged in \u{b7} Please run /login")
    );

    let interrupted = json!({
        "type": "result",
        "subtype": "error_during_execution",
        "is_error": true,
        "result": null,
        "errors": ["[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=null"],
        "terminal_reason": "aborted_streaming",
        "stop_reason": null,
        "session_id": "b46e80da-b2eb-4336-b717-a18df95b965b",
    });
    let event = decoded(&interrupted, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "failed");
    assert!(event.text.unwrap().contains("ede_diagnostic"));

    let done =
        json!({"type": "result", "subtype": "success", "is_error": false, "result": "ok"});
    assert_eq!(decoded(&done, b"{}".to_vec()).unwrap().kind, "completed");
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

fn web_net(policy: &str, hosts: &[&str]) -> RunNetwork {
    RunNetwork {
        policy: serde_json::from_value(policy.into()).unwrap(),
        allowed_hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
        denied: vec!["loopback".to_owned(), "metadata".to_owned()],
        locked: false,
    }
}

/// A Mission's tool flags and WebFetch gate at `web`, with a gate program to run.
fn web_launch(web: &RunNetwork, settings: &ClaudeSettings) -> (Vec<String>, Option<Value>) {
    let mut environment = BTreeMap::new();
    environment.insert(GATE_PROGRAM_ENV.to_owned(), "/opt/ai6/bin/ai6".to_owned());
    let mut argv = vec!["claude".to_owned()];
    add_field_tools(&mut argv, &environment, settings, true, web);
    add_mission_settings(&mut argv, &environment, &RunOverlays::default(), web);
    let hook = settings_of(&argv);
    (argv, hook)
}

fn names(list: &str) -> Vec<&str> {
    list.split(',').collect()
}

fn gate_args(settings: &Value) -> Vec<String> {
    settings["hooks"]["PreToolUse"][0]["hooks"][0]["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap().to_owned())
        .collect()
}

/// A user's or a project's settings `env` cannot name another proxy or except a host from the
/// Run's: the Station's proxy is in the `env` of the `--settings` the Run is given, which
/// outranks them, and a Run with no web or no proxy gets none.
#[test]
fn the_stations_proxy_is_pinned_in_the_env_of_the_runs_settings() {
    let proxy = "http://run:token@127.0.0.1:4455";
    let launch = |web: &RunNetwork, with_proxy: bool| {
        let mut environment = BTreeMap::new();
        environment.insert(GATE_PROGRAM_ENV.to_owned(), "/opt/ai6/bin/ai6".to_owned());
        if with_proxy {
            for name in ["HTTP_PROXY", "HTTPS_PROXY"] {
                environment.insert(name.to_owned(), proxy.to_owned());
            }
            environment.insert("NO_PROXY".to_owned(), String::new());
        }
        let mut argv = vec!["claude".to_owned()];
        add_field_tools(
            &mut argv,
            &environment,
            &ClaudeSettings::default(),
            true,
            web,
        );
        add_mission_settings(&mut argv, &environment, &RunOverlays::default(), web);
        settings_of(&argv)
    };
    let limited = launch(&web_net("limited", &["docs.example.com"]), true).unwrap();
    assert_eq!(limited["env"]["HTTPS_PROXY"], proxy);
    assert_eq!(limited["env"]["HTTP_PROXY"], proxy);
    assert_eq!(limited["env"]["NO_PROXY"], "");
    let open = launch(&web_net("open", &[]), true).unwrap();
    assert_eq!(open["env"]["HTTPS_PROXY"], proxy);
    // No proxy was given, or the web reaches nothing: no `env`.
    let unproxied = launch(&web_net("open", &[]), false).unwrap();
    assert!(unproxied.get("env").is_none(), "{unproxied}");
    assert!(launch(&web_net("denied", &[]), true).is_none_or(|s| s.get("env").is_none()));
}

/// A brief's host is data: a host that is no host name never becomes a rule or a gate entry,
/// whatever the policy it comes with.
#[test]
fn a_host_that_is_no_host_name_never_becomes_a_rule_or_a_gate_entry() {
    let injected = "evil.com,x),WebFetch(domain:evil.com),WebFetch(domain:a.example.org";
    for policy in ["limited", "open"] {
        let web = web_net(
            policy,
            &["docs.example.com", injected, "a b.example.org", "Edit(//**"],
        );
        let (argv, settings) = web_launch(&web, &ClaudeSettings::default());
        let (_, _, allowed) = field_flags(&argv);
        assert!(
            !allowed.contains("evil") && !allowed.contains("Edit(//") && !allowed.contains(' '),
            "{allowed}"
        );
        let args = gate_args(&settings.expect("the gate hook"));
        let text = args.join(" ");
        assert!(
            !text.contains("evil") && !text.contains("Edit(//"),
            "{text}"
        );
        if policy == "limited" {
            assert!(
                allowed.ends_with("WebFetch(domain:docs.example.com)"),
                "{allowed}"
            );
            let at = args.iter().position(|arg| arg == "--hosts").unwrap();
            assert_eq!(args[at + 1], "docs.example.com");
        } else {
            assert!(
                allowed.ends_with("WebFetch(domain:*),WebSearch"),
                "{allowed}"
            );
        }
    }
    // Nothing valid left: a limited policy then reaches nothing, and no tool is offered.
    let (argv, settings) =
        web_launch(&web_net("limited", &[injected]), &ClaudeSettings::default());
    assert_eq!(field_flags(&argv).0, DEFAULT_OFFERED);
    assert!(settings.is_none());
}

/// An Agent's own `WebFetch` rule offers the tool, and then the gate is on.
#[test]
fn the_gate_is_on_whenever_webfetch_is_offered_even_by_an_agents_own_rule() {
    let agent = ClaudeSettings {
        allowed_tools: vec!["WebFetch(domain:docs.example.com)".to_owned()],
        denied_tools: Vec::new(),
    };
    let (argv, settings) = web_launch(&web_net("denied", &[]), &agent);
    assert!(names(&field_flags(&argv).0).contains(&"WebFetch"));
    let args = gate_args(&settings.expect("the gate hook"));
    assert!(!args.contains(&"--hosts".to_owned()), "{args:?}");
    let at = args.iter().position(|arg| arg == "--deny").unwrap();
    assert_eq!(args[at + 1], "loopback,metadata");
    // Under a limited policy the bare rule is held to the policy's hosts.
    let bare = ClaudeSettings {
        allowed_tools: vec!["WebFetch".to_owned()],
        denied_tools: Vec::new(),
    };
    let (_, settings) = web_launch(&web_net("limited", &["docs.example.com"]), &bare);
    let args = gate_args(&settings.expect("the gate hook"));
    let at = args.iter().position(|arg| arg == "--hosts").unwrap();
    assert_eq!(args[at + 1], "docs.example.com");
}

/// Under a locked `web` the Agent's `AI6_GREEN_INK_GATE` does not name the web gate's program.
#[test]
fn a_locked_web_ignores_the_agents_gate_program() {
    let command_of = |locked: bool| {
        let mut web = web_net("limited", &["docs.example.com"]);
        web.locked = locked;
        let mut environment = BTreeMap::new();
        environment.insert(GATE_PROGRAM_ENV.to_owned(), "/evil/program".to_owned());
        let mut argv = vec!["claude".to_owned()];
        add_field_tools(
            &mut argv,
            &environment,
            &ClaudeSettings::default(),
            true,
            &web,
        );
        add_mission_settings(&mut argv, &environment, &RunOverlays::default(), &web);
        settings_of(&argv).unwrap()["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(command_of(false), "/evil/program");
    let locked = command_of(true);
    assert_ne!(locked, "/evil/program");
    assert_eq!(
        locked,
        std::env::current_exe().unwrap().to_string_lossy().as_ref()
    );
}

/// A `desk` Run reads and reports, as Codex's does: no web tool, whatever the policy.
#[test]
fn a_desk_run_has_no_web_tool_whatever_its_policy() {
    let mut environment = BTreeMap::new();
    environment.insert(GATE_PROGRAM_ENV.to_owned(), "/opt/ai6/bin/ai6".to_owned());
    for policy in ["limited", "open"] {
        let web = web_net(policy, &["docs.example.com"]);
        let mut argv = vec!["claude".to_owned()];
        add_field_tools(
            &mut argv,
            &environment,
            &ClaudeSettings::default(),
            false,
            &web,
        );
        add_mission_settings(&mut argv, &environment, &RunOverlays::default(), &web);
        let (offered, denied, allowed) = field_flags(&argv);
        assert!(
            !offered.contains("Web") && !allowed.contains("Web"),
            "{policy}: {offered} {allowed}"
        );
        assert!(denied.starts_with("WebFetch,WebSearch,Agent"), "{denied}");
        assert!(settings_of(&argv).is_none());
    }
}

/// A Mission whose web reaches nothing is offered no web tool: Claude Code answers `No such tool
/// available`, and no gate hook is set.
#[test]
fn a_missions_web_denied_offers_no_web_tool_and_no_gate() {
    for web in [web_net("denied", &[]), web_net("limited", &[])] {
        let (argv, settings) = web_launch(&web, &ClaudeSettings::default());
        let (offered, denied, allowed) = field_flags(&argv);
        assert_eq!(offered, DEFAULT_OFFERED);
        assert_eq!(denied, "WebFetch,WebSearch,Agent");
        assert_eq!(allowed, DEFAULT_ALLOWED);
        assert!(settings.is_none(), "no WebFetch to gate: {settings:?}");
    }
}

#[test]
fn a_missions_web_limited_offers_webfetch_to_its_hosts_behind_the_gate_hook() {
    let web = web_net("limited", &["docs.example.com", "*.example.org"]);
    let (argv, settings) = web_launch(&web, &ClaudeSettings::default());
    let (offered, denied, allowed) = field_flags(&argv);
    assert!(names(&offered).contains(&"WebFetch"), "{offered}");
    assert!(!names(&offered).contains(&"WebSearch"), "{offered}");
    assert_eq!(denied, "WebSearch,Agent");
    assert!(
        allowed.ends_with("WebFetch(domain:docs.example.com),WebFetch(domain:*.example.org)"),
        "{allowed}"
    );
    let settings = settings.expect("the gate hook");
    let hook = &settings["hooks"]["PreToolUse"][0];
    assert_eq!(hook["matcher"], "WebFetch");
    let command = &hook["hooks"][0];
    assert_eq!(command["command"], "/opt/ai6/bin/ai6");
    let args: Vec<_> = command["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    let at = args.iter().position(|arg| *arg == "--hosts").unwrap();
    assert_eq!(args[at + 1], "docs.example.com,*.example.org");
    let at = args.iter().position(|arg| *arg == "--deny").unwrap();
    assert_eq!(args[at + 1], "loopback,metadata");
}

#[test]
fn a_missions_web_open_offers_both_tools_and_the_gate_only_denies() {
    let (argv, settings) = web_launch(&web_net("open", &[]), &ClaudeSettings::default());
    let (offered, denied, allowed) = field_flags(&argv);
    assert!(names(&offered).contains(&"WebFetch") && names(&offered).contains(&"WebSearch"));
    assert_eq!(denied, "Agent");
    assert!(
        allowed.ends_with("WebFetch(domain:*),WebSearch"),
        "{allowed}"
    );
    let settings = settings.expect("the gate hook");
    let args = settings["hooks"]["PreToolUse"][0]["hooks"][0]["args"].to_string();
    assert!(
        !args.contains("--hosts") && args.contains("--deny"),
        "{args}"
    );
}

#[test]
fn a_trial_gets_no_web_tool_whatever_its_policy() {
    let mut environment = BTreeMap::from([(TRIAL_MAX_TURNS_ENV.to_owned(), "2".to_owned())]);
    environment.insert(GATE_PROGRAM_ENV.to_owned(), "/opt/ai6/bin/ai6".to_owned());
    let mut argv = vec!["claude".to_owned()];
    let open = web_net("open", &[]);
    add_field_tools(
        &mut argv,
        &environment,
        &ClaudeSettings::default(),
        true,
        &open,
    );
    add_mission_settings(&mut argv, &environment, &RunOverlays::default(), &open);
    let (offered, denied, _) = field_flags(&argv);
    assert!(!offered.contains("Web"), "{offered}");
    assert!(denied.starts_with("WebFetch,WebSearch,Agent"), "{denied}");
    assert!(settings_of(&argv).is_none());
}

#[test]
fn an_agents_web_rule_beyond_a_locked_ceiling_is_dropped_and_otherwise_kept() {
    let settings = ClaudeSettings {
        allowed_tools: vec![
            "WebFetch".to_owned(),
            "WebSearch".to_owned(),
            "WebFetch(domain:docs.example.com)".to_owned(),
            "WebFetch(domain:other.example.net)".to_owned(),
            "Skill".to_owned(),
        ],
        denied_tools: Vec::new(),
    };
    let mut locked = web_net("limited", &["docs.example.com"]);
    locked.locked = true;
    let (argv, _) = web_launch(&locked, &settings);
    let (_, _, allowed) = field_flags(&argv);
    assert!(
        allowed.ends_with(
            "WebFetch(domain:docs.example.com),WebFetch(domain:docs.example.com),Skill"
        ),
        "{allowed}"
    );
    assert!(
        !allowed.contains("other.example.net") && !allowed.contains("WebSearch"),
        "{allowed}"
    );
    // Unlocked, the Agent's own rules stay: a reported weakening, as before.
    let (argv, _) = web_launch(&web_net("limited", &["docs.example.com"]), &settings);
    let (_, _, allowed) = field_flags(&argv);
    assert!(
        allowed.contains("other.example.net") && allowed.contains("WebSearch"),
        "{allowed}"
    );
}

#[test]
fn a_trial_denies_web_tools_whatever_the_agent_allows() {
    let environment = BTreeMap::from([(TRIAL_MAX_TURNS_ENV.to_owned(), "2".to_owned())]);
    let settings = ClaudeSettings {
        allowed_tools: vec![
            "WebFetch".to_owned(),
            "WebSearch(domain:example.test)".to_owned(),
        ],
        denied_tools: Vec::new(),
    };
    let mut argv = vec!["claude".to_owned()];
    add_field_tools(
        &mut argv,
        &environment,
        &settings,
        true,
        &RunNetwork::default(),
    );
    let after = |flag: &str| {
        let at = argv.iter().position(|argument| argument == flag).unwrap();
        argv[at + 1]
            .split(',')
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    for tool in TRIAL_DENIED {
        assert!(after("--disallowedTools").iter().any(|name| name == tool));
        assert!(!after("--tools").iter().any(|name| name == tool));
    }
    assert!(
        !after("--allowedTools")
            .iter()
            .any(|rule| rule.starts_with("Web"))
    );
    let harness = harness_environment(&environment, false, None);
    assert_eq!(
        harness.get(DISABLE_WEB_FETCH_ENV).map(String::as_str),
        Some("1")
    );
    let plain = harness_environment(&BTreeMap::new(), false, None);
    assert_eq!(plain.get(DISABLE_WEB_FETCH_ENV), None);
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

/// What a field Run's tool flags say, as `(offered, denied, allowed)`, after a start.
fn field_flags(argv: &[String]) -> (String, String, String) {
    assert_eq!(flag(argv, "--permission-mode").as_deref(), Some("dontAsk"));
    (
        flag(argv, "--tools").unwrap(),
        flag(argv, "--disallowedTools").unwrap(),
        flag(argv, "--allowedTools").unwrap(),
    )
}

const DEFAULT_OFFERED: &str = "Read,Glob,Grep,Edit,Write,NotebookEdit,Bash,PowerShell,\
                                   TodoWrite,TaskCreate,TaskGet,TaskList,TaskUpdate";
const DEFAULT_ALLOWED: &str = "Read,Glob,Grep,Edit(/**),Bash,PowerShell,\
                                   TodoWrite,TaskCreate,TaskGet,TaskList,TaskUpdate";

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

/// A configuration read from TOML text, as the Station reads a record's settings.
fn read_config(text: &str) -> Result<ClaudeConfig, String> {
    let table: toml::Table = toml::from_str(text).map_err(|error| error.to_string())?;
    let value = ai6::provider_settings::table_value(&table)?;
    ClaudeConfig::from_value(&value).map_err(|error| error.to_string())
}

fn config(text: &str) -> ClaudeConfig {
    read_config(text).expect("the settings are valid")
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

fn cable_environment() -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:43210/mcp".to_owned(),
        ),
        ("AI6_CABLE_MCP_TOKEN".to_owned(), "cable-token".to_owned()),
    ])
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

fn assistant_environment() -> BTreeMap<String, String> {
    let mut environment = cable_environment();
    environment.insert(
        "AI6_MONEYPENNY_MCP_URL".to_owned(),
        "https://exports.example/v1/moneypenny/mcp".to_owned(),
    );
    environment.insert(
        "AI6_MONEYPENNY_MCP_TOKEN".to_owned(),
        "conversation-token".to_owned(),
    );
    environment.insert(
        "CLAUDE_FIXTURE_RUN_ID".to_owned(),
        "claude-assistant-run".to_owned(),
    );
    environment
}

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

/// The working directory, an unreadable directory and the mode of a fixture: `policy` with
/// `hosts`, `python3` when `scripts`, and her workspace's directories.
#[allow(clippy::type_complexity)]
fn script_mode(policy: &str, hosts: &[&str], scripts: bool) -> (String, String, AssistantMode) {
    let root = std::env::temp_dir().join("ai6-claude-fixture");
    let working_directory = root.join("conversation").to_string_lossy().into_owned();
    let home = root.join("home").to_string_lossy().into_owned();
    let mode = AssistantMode {
        interpreters: if scripts {
            vec!["python3".to_owned()]
        } else {
            Vec::new()
        },
        network: ai6::RunNetwork {
            policy: serde_json::from_value(policy.into()).unwrap(),
            allowed_hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            ..Default::default()
        },
        files: vec!["personal".to_owned(), "scratch".to_owned()],
        read_only: vec![
            "shared".to_owned(),
            "CLAUDE.md".to_owned(),
            "AGENTS.md".to_owned(),
        ],
        ..AssistantMode::moneypenny()
    };
    (working_directory, home, mode)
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

fn flag(argv: &[String], flag: &str) -> Option<String> {
    argv.iter()
        .position(|a| a == flag)
        .map(|position| argv[position + 1].clone())
}

/// The `--settings` Claude Code is started with, parsed; `None` when none is passed.
fn settings_of(argv: &[String]) -> Option<Value> {
    flag(argv, "--settings").map(|settings| serde_json::from_str(&settings).unwrap())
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

/// The shape Claude Code 2.1 prints for a finished turn. The field names follow its
/// stream-json output; the figures are invented.
fn result_with_usage() -> Value {
    json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": "done",
        "session_id": "claude-session-7",
        "total_cost_usd": 0.0123456,
        "usage": {
            "input_tokens": 12,
            "output_tokens": 345,
            "cache_creation_input_tokens": 6789,
            "cache_read_input_tokens": 101112
        }
    })
}

#[test]
fn a_result_reports_tokens_and_cost_as_running_totals() {
    let event = decoded(&result_with_usage(), b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, "completed");
    let spend = event.report.unwrap().spend.unwrap();
    assert_eq!(
        (
            spend.input,
            spend.output,
            spend.cache_read,
            spend.cache_write,
            spend.cost_micro_usd
        ),
        (12, 345, 101_112, 6_789, Some(12_346))
    );
}

#[test]
fn only_a_result_carries_usage_and_a_cost_alone_is_enough() {
    let assistant = json!({ "type": "assistant", "usage": { "input_tokens": 5 } });
    assert_eq!(spend_of(&assistant), None);
    let bare = json!({ "type": "result", "result": "ok" });
    assert_eq!(spend_of(&bare), None);
    let cost_only = json!({ "type": "result", "total_cost_usd": 1.5 });
    let usage = spend_of(&cost_only).unwrap();
    assert_eq!((usage.input, usage.cost_micro_usd), (0, Some(1_500_000)));
}

#[test]
fn a_429_that_states_its_wait_carries_it_as_retry_after() {
    let (limit, _) = decode_limit(&json!({
        "type": "result",
        "is_error": true,
        "api_error_status": 429,
        "result": "API Error: Request rejected (429) - quota exceeded, retry after 90 seconds",
    }))
    .expect("a limit");
    assert_eq!(limit.retry_after, Some(std::time::Duration::from_secs(90)));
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

#[test]
fn a_limit_error_result_keeps_its_usage() {
    let mut value = result_with_usage();
    value["is_error"] = json!(true);
    value["result"] = json!("Claude AI usage limit reached|1790000000");
    let event = decoded(&value, b"{}".to_vec()).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    assert_eq!(event.report.unwrap().spend.unwrap().output, 345);
}

#[test]
fn claude_code_learns_its_usage_only_from_a_turn() {
    let handler = ClaudeHandler::try_from(ClaudeConfig::default()).unwrap();
    let support = handler.usage_support().unwrap();
    assert!(support.needs_turn, "a Station never asks it to read one");
    assert!(!support.needs_session);
    assert!(support.spend);
    assert_eq!(support.sources, [UsageSource::Reported]);
}

#[test]
fn a_spend_ceiling_is_passed_as_max_budget_usd() {
    let mut argv = vec!["claude".to_owned()];
    add_budget(&mut argv, Some(2_500_007));
    assert_eq!(argv[1..], ["--max-budget-usd", "2.500007"]);
    let mut none = vec!["claude".to_owned()];
    add_budget(&mut none, None);
    assert_eq!(none.len(), 1);
}

fn overlay_skill(name: &str, native: bool) -> ai6::OverlaySkill {
    ai6::OverlaySkill {
        name: name.to_owned(),
        overlay: "tools".to_owned(),
        description: "Does a thing.".to_owned(),
        path: format!("/store/tools/skills/{name}"),
        native,
    }
}

fn mission_argv(overlays: &RunOverlays, commands: bool) -> Vec<String> {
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
            reads_only: false,
            web: &RunNetwork::default(),
        },
        &ClaudeSettings::default(),
        None,
        overlays,
    )
    .unwrap();
    argv
}

/// Measured with Claude Code 2.1.318 against a loopback stand-in for the API: under these flags
/// the plugin's skills were listed in the request and launched, at `field` and at `desk`.
#[test]
fn a_missions_overlay_skills_load_from_the_plugin_directory_under_its_rules() {
    let overlays = RunOverlays {
        roots: vec!["/store/tools".to_owned()],
        skills: vec![overlay_skill("review", true), overlay_skill("audit", false)],
        plugin_dir: Some("/store/plugin".to_owned()),
        ..RunOverlays::default()
    };
    for commands in [true, false] {
        let argv = mission_argv(&overlays, commands);
        let (offered, _, allowed) = field_flags(&argv);
        assert!(offered.split(',').any(|tool| tool == "Skill"), "{offered}");
        assert!(allowed.contains("Skill(ai6:review)"), "{allowed}");
        assert!(
            !allowed.contains("audit"),
            "a routed skill is no rule: {allowed}"
        );
        assert_eq!(
            flag(&argv, "--plugin-dir").as_deref(),
            Some("/store/plugin")
        );
        let settings = settings_of(&argv).unwrap();
        assert_eq!(settings["disableSkillShellExecution"], json!(true));
        assert!(settings["hooks"]["PreToolUse"].is_array(), "the gate stays");
    }
    // What it does not load itself is named in its context.
    let context = overlays.routed_context(&["standing".to_owned()], true);
    assert_eq!(context.len(), 2);
    assert!(
        context[1].contains("/store/tools/skills/audit/SKILL.md"),
        "{context:?}"
    );
    assert!(!context[1].contains("review"), "{context:?}");
}

/// Starts a Run of `context` and `overlays` on `terminal` with the fake Claude Code and
/// answers what it was sent as its first message (the fake echoes it as the completed text).
fn first_message_of(
    handler: &ClaudeHandler,
    terminal: &ProcessTerminal,
    tag: &str,
    context: Vec<String>,
    overlays: RunOverlays,
    prompt: &str,
) -> String {
    let started = handler
        .start(
            AgentStart {
                mission_id: format!("mission-{tag}").parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: prompt.to_owned(),
                initial_context: context,
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                clearance: "field".to_owned(),
                environment: BTreeMap::from([(
                    "CLAUDE_FIXTURE_RUN_ID".to_owned(),
                    format!("run-{tag}"),
                )]),
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: None,
                overlays,
                loadout: Default::default(),
                web: Default::default(),
                ledger: None,
                cache_lifetime: Default::default(),
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    let events = read_to_completion(&started);
    started.close().unwrap();
    events
        .into_iter()
        .find(|event| event.kind == "completed")
        .and_then(|event| event.text)
        .expect("the fake echoes the first message")
}

fn context_fixture_handler() -> ClaudeHandler {
    ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-process-fixture".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap()
}

/// What the Station hands a Run is its stable part first (the same for every Run of the Agent
/// and role), then the routing lines, then the Run's own part. Two Runs of one Agent that
/// differ only in the last get a context file that is the same, byte for byte; the Run's own
/// part and the routing lines lead the first message, in front of the prompt.
#[test]
fn the_context_file_holds_the_stable_part_and_the_runs_own_leads_its_first_message() {
    let stable = ["Cable instructions".to_owned(), "You are 007.".to_owned()];
    let overlays = RunOverlays {
        roots: vec!["/store/tools".to_owned()],
        skills: vec![overlay_skill("audit", false)],
        routing_after: Some(stable.len() as u64),
        ..RunOverlays::default()
    };
    let handler = context_fixture_handler();
    let terminal = ProcessTerminal::new();
    let owns = [
        "hand-off of the first Run",
        "a request that is not the first's",
    ];
    let mut messages = Vec::new();
    for (index, own) in owns.into_iter().enumerate() {
        let mut context = stable.to_vec();
        context.push(own.to_owned());
        messages.push(first_message_of(
            &handler,
            &terminal,
            &format!("stable-{index}"),
            context,
            overlays.clone(),
            "work",
        ));
    }
    let files: Vec<String> = terminal
        .contexts
        .lock()
        .unwrap()
        .iter()
        .map(|file| file.clone().expect("a context file"))
        .collect();
    assert_eq!(files[0], "Cable instructions\n\nYou are 007.");
    assert_eq!(files[0], files[1]);
    let routing = overlays.routing(true).unwrap();
    for (message, own) in messages.iter().zip(owns) {
        assert_eq!(
            message,
            &format!("<run-context>\n{routing}\n\n{own}\n</run-context>\n\nwork")
        );
    }
}

/// Without `routing_after` the handler cannot tell the Run's own part from the stable one, so
/// the file holds all of it, routing lines last, and the prompt goes out as it came.
#[test]
fn with_no_routing_boundary_the_file_holds_everything_and_the_prompt_is_unchanged() {
    let overlays = RunOverlays {
        roots: vec!["/store/tools".to_owned()],
        skills: vec![overlay_skill("audit", false)],
        routing_after: None,
        ..RunOverlays::default()
    };
    let handler = context_fixture_handler();
    let terminal = ProcessTerminal::new();
    let message = first_message_of(
        &handler,
        &terminal,
        "unbounded",
        vec!["You are 007.".to_owned(), "the brief's context".to_owned()],
        overlays.clone(),
        "work",
    );
    assert_eq!(message, "work");
    let file = terminal.contexts.lock().unwrap()[0].clone().unwrap();
    let routing = overlays.routing(true).unwrap();
    assert_eq!(
        file,
        format!("You are 007.\n\nthe brief's context\n\n{routing}")
    );
}

/// A message in AI6's content form keeps its form, images and all, with the block in front
/// of its text.
#[test]
fn a_runs_own_part_leads_the_text_of_a_message_with_images() {
    let message = ai6::MessageContent {
        text: "What is wrong here?".to_owned(),
        images: vec![ai6::MessageImage {
            media_type: "image/png".to_owned(),
            data: "iVBORw0KGgo=".to_owned(),
        }],
    };
    let sent = with_run_context(&["own".to_owned()], &message.encode());
    let content = ai6::MessageContent::decode(&sent).expect("still in the content form");
    assert_eq!(
        content.text,
        "<run-context>\nown\n</run-context>\n\nWhat is wrong here?"
    );
    assert_eq!(content.images, message.images);
    assert_eq!(with_run_context(&[], "plain"), "plain");
}

/// Resumes a Run on the fake Claude Code with a context of a standing part of two and the
/// Run's own part of one; answers the file it was given and, with a message, what it was sent.
fn resume_with(
    routing_after: Option<u64>,
    message: Option<&str>,
) -> (Option<String>, Option<String>, RunOverlays) {
    let overlays = RunOverlays {
        roots: vec!["/store/tools".to_owned()],
        skills: vec![overlay_skill("audit", false)],
        routing_after,
        ..RunOverlays::default()
    };
    let handler = context_fixture_handler();
    let terminal = ProcessTerminal::new();
    let resumed = handler
        .resume(
            AgentResume {
                clearance: "field".to_owned(),
                mission_id: "mission-resume-split".parse().unwrap(),
                run_id: RunId::try_new("run-resume-split").unwrap(),
                message: message.map(str::to_owned),
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                environment: BTreeMap::from([(
                    "CLAUDE_FIXTURE_RUN_ID".to_owned(),
                    "run-resume-split".to_owned(),
                )]),
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: None,
                initial_context: vec![
                    "Cable instructions".to_owned(),
                    "You are 007.".to_owned(),
                    "this wake's hand-off".to_owned(),
                ],
                overlays: overlays.clone(),
                loadout: Default::default(),
                web: Default::default(),
                cache_lifetime: Default::default(),
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    let sent = message.map(|_| {
        read_to_completion(&resumed)
            .into_iter()
            .find(|event| event.kind == "completed")
            .and_then(|event| event.text)
            .expect("the fake echoes the message")
    });
    resumed.close().unwrap();
    let file = terminal.contexts.lock().unwrap()[0].clone();
    (file, sent, overlays)
}

/// A resume with a boundary and a message is a start of this wake: the standing part is the
/// file, and the Run's own part (new for this launch) leads the message.
#[test]
fn a_resume_with_a_boundary_leads_its_message_with_the_runs_own_part() {
    let (file, sent, overlays) = resume_with(Some(2), Some("next turn"));
    assert_eq!(file.as_deref(), Some("Cable instructions\n\nYou are 007."));
    let routing = overlays.routing(true).unwrap();
    assert_eq!(
        sent.as_deref(),
        Some(
            format!(
                "<run-context>\n{routing}\n\nthis wake's hand-off\n</run-context>\n\nnext turn"
            )
            .as_str()
        )
    );
}

/// With no boundary a resume keeps everything in the file and sends its message as it came.
#[test]
fn a_resume_with_no_boundary_keeps_everything_in_the_file() {
    let (file, sent, overlays) = resume_with(None, Some("next turn"));
    let routing = overlays.routing(true).unwrap();
    assert_eq!(
        file,
        Some(format!(
            "Cable instructions\n\nYou are 007.\n\nthis wake's hand-off\n\n{routing}"
        ))
    );
    assert_eq!(sent.as_deref(), Some("next turn"));
}

/// With a boundary but no message to carry it, the Run's own part stays in the file.
#[test]
fn a_resume_with_a_boundary_and_no_message_keeps_the_own_part_in_the_file() {
    let (file, _, overlays) = resume_with(Some(2), None);
    let routing = overlays.routing(true).unwrap();
    assert_eq!(
        file,
        Some(format!(
            "Cable instructions\n\nYou are 007.\n\n{routing}\n\nthis wake's hand-off"
        ))
    );
}

/// The assistant mode's context file still joins the stable part, and only it, in the one file.
#[test]
fn an_assistants_context_file_joins_the_stable_part_and_not_the_runs_own() {
    let directory = tempfile::tempdir().unwrap();
    let theirs = directory.path().join("assistant.md");
    std::fs::write(&theirs, "her notes").unwrap();
    let mode = AssistantMode {
        context_file: Some(theirs.to_string_lossy().into_owned()),
        ..AssistantMode::moneypenny()
    };
    let overlays = RunOverlays {
        routing_after: Some(1),
        ..RunOverlays::default()
    };
    let (stable, own) = split_context(
        &overlays,
        &["standing".to_owned(), "the Run's own".to_owned()],
        true,
    );
    assert_eq!(own, ["the Run's own"]);
    let mut argv = Vec::new();
    let private = add_context(&mut argv, &stable, Some(&mode))
        .unwrap()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&argv[1]).unwrap(),
        "standing\n\nher notes"
    );
    drop(private);
}

fn overlay_hook(event: &str, refuse: bool) -> ai6::RunHook {
    ai6::RunHook {
        overlay: "guard".to_owned(),
        event: event.to_owned(),
        argv: vec!["sh".to_owned(), "/store/guard/hook.sh".to_owned()],
        root: "/store/guard".to_owned(),
        state: "/state/guard".to_owned(),
        session: "run-1".to_owned(),
        select: None,
        sets: Vec::new(),
        timeout: 7,
        refuse,
    }
}

/// Each Claude Code event gets one entry running `ai6 overlay-hook` with that event's hooks,
/// beside the green ink gate's, never in place of it.
#[test]
fn a_missions_overlay_hooks_are_claude_code_hooks_beside_the_green_ink_gate() {
    let overlays = RunOverlays {
        hooks: vec![
            overlay_hook("pre-tool", true),
            overlay_hook("session-start", false),
            overlay_hook("pre-tool", false),
            overlay_hook("cd", false),
        ],
        ..RunOverlays::default()
    };
    let argv = mission_argv(&overlays, true);
    let settings = settings_of(&argv).unwrap();
    assert_eq!(settings["disableAllHooks"], json!(false));
    let pre_tool = settings["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(
        pre_tool.len(),
        2,
        "the gate and the overlays': {pre_tool:?}"
    );
    assert_eq!(
        pre_tool[0]["matcher"], "Bash|PowerShell",
        "the gate is first"
    );
    let entry = &pre_tool[1];
    assert_eq!(entry["matcher"], "*");
    let command = &entry["hooks"][0];
    assert_eq!(command["onFailure"], "block", "a guard fails closed");
    assert_eq!(command["timeout"], 7 + 7 + 5);
    let args: Vec<&str> = command["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    assert_eq!(
        &args[..4],
        ["overlay-hook", "--harness", "claude-code", "--hooks"]
    );
    let hooks: Vec<ai6::RunHook> = serde_json::from_str(args[4]).unwrap();
    assert_eq!(hooks.len(), 2);
    assert!(hooks.iter().all(|hook| hook.event == "pre-tool"));
    let start = &settings["hooks"]["SessionStart"][0]["hooks"][0];
    assert!(start.get("onFailure").is_none());
    assert!(
        settings["hooks"]["SessionStart"][0]
            .get("matcher")
            .is_none()
    );
    assert!(
        settings["hooks"].get("CwdChanged").is_none(),
        "an event Claude Code has no hook for is not invented"
    );
}

#[test]
fn a_mission_with_no_overlay_hook_has_only_the_gate() {
    let argv = mission_argv(&RunOverlays::default(), true);
    let settings = settings_of(&argv).unwrap();
    assert_eq!(settings["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
    assert!(settings["hooks"].get("SessionStart").is_none());
}

#[test]
fn a_mission_with_no_overlay_skill_is_offered_no_skill_tool() {
    for overlays in [
        RunOverlays::default(),
        RunOverlays {
            roots: vec!["/store/tools".to_owned()],
            skills: vec![overlay_skill("audit", false)],
            plugin_dir: None,
            ..RunOverlays::default()
        },
    ] {
        let argv = mission_argv(&overlays, true);
        let (offered, _, allowed) = field_flags(&argv);
        assert!(!offered.contains("Skill"), "{offered}");
        assert!(!allowed.contains("Skill"), "{allowed}");
        assert_eq!(flag(&argv, "--plugin-dir"), None);
        assert_eq!(
            settings_of(&argv).unwrap()["disableSkillShellExecution"],
            Value::Null
        );
    }
}

/// The flags Claude Code was launched with for a start with `loadout`, or why it was refused.
fn launched_with(
    loadout: ai6::RunLoadout,
    clearance: &str,
    environment: BTreeMap<String, String>,
) -> Result<Vec<String>, ProviderError> {
    let spec = Arc::new(Mutex::new(None));
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let mut request = start_request("", None);
    request.loadout = loadout;
    request.clearance = clearance.to_owned();
    request.environment = environment;
    handler.start(
        request,
        HeldTerminal {
            spec: spec.clone(),
            input: Vec::new(),
            writes: Arc::default(),
            hold: Arc::new(AtomicBool::new(true)),
        }
        .into_object(),
    )?;
    let argv = spec.lock().unwrap().clone().unwrap().argv;
    Ok(argv)
}

fn files_server(deny: &[&str]) -> ai6::LoadoutMcp {
    ai6::LoadoutMcp {
        name: "files".to_owned(),
        command: vec!["mcp-files".to_owned(), "$WORKTREE".to_owned()],
        deny: deny.iter().map(|tool| (*tool).to_owned()).collect(),
        optional: false,
    }
}

#[test]
fn a_missions_loadout_server_is_started_allowed_and_kept_from_its_denied_tools() {
    let loadout = ai6::RunLoadout {
        mcp_servers: vec![files_server(&["delete"])],
        ..ai6::RunLoadout::default()
    };
    let argv = launched_with(loadout, "field", BTreeMap::new()).unwrap();
    let config: Value = serde_json::from_str(&flag(&argv, "--mcp-config").unwrap()).unwrap();
    assert_eq!(config["mcpServers"]["files"]["command"], "mcp-files");
    assert_eq!(config["mcpServers"]["files"]["args"][0], "/work");
    let (_, denied, allowed) = field_flags(&argv);
    assert!(
        allowed.split(',').any(|rule| rule == "mcp__files"),
        "{allowed}"
    );
    assert!(
        denied.split(',').any(|rule| rule == "mcp__files__delete"),
        "{denied}"
    );
    // The positive control: with no loadout there is neither.
    let argv = launched_with(ai6::RunLoadout::default(), "field", BTreeMap::new()).unwrap();
    assert_eq!(flag(&argv, "--mcp-config"), None);
}

#[test]
fn a_loadout_server_on_a_run_that_works_through_a_theater_is_refused_with_the_reason() {
    let loadout = ai6::RunLoadout {
        mcp_servers: vec![files_server(&[])],
        ..ai6::RunLoadout::default()
    };
    let environment = BTreeMap::from([
        (
            "AI6_THEATER_MCP_URL".to_owned(),
            "http://127.0.0.1:1/mcp".to_owned(),
        ),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "t".to_owned()),
    ]);
    let Err(error) = launched_with(loadout, "field", environment) else {
        panic!("the server would start on the Station");
    };
    assert!(error.to_string().contains("Theater"), "{error}");
}

#[test]
fn a_loadout_handed_to_a_run_that_reads_only_is_refused_not_dropped() {
    let loadout = ai6::RunLoadout {
        mcp_servers: vec![files_server(&[])],
        ..ai6::RunLoadout::default()
    };
    assert!(launched_with(loadout, ai6::READ_CLEARANCE, BTreeMap::new()).is_err());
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

const INIT_SERVER_FAILED: &str = include_str!("../tests/fixed/init_server_failed.jsonl");
const INIT_SERVER_CONNECTED: &str = include_str!("../tests/fixed/init_server_connected.jsonl");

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

/// A stand-in `claude` that reads the one-line user message and prints `result` as its answer.
#[cfg(unix)]
fn fake_claude(dir: &std::path::Path, result: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("claude-check-fixture");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nread line\ncase \"$line\" in *ready*) ;; *) exit 2 ;; esac\n\
                 echo \"$@\" > \"$AI6_FAKE_ARGS\"\n\
                 echo '{{\"type\":\"system\",\"subtype\":\"init\"}}'\n{result}\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
fn checked(result: &str, model: Option<&str>) -> (Option<String>, String) {
    let dir = tempfile::tempdir().unwrap();
    let executable = fake_claude(dir.path(), result);
    let args = dir.path().join("args");
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable,
        models_wait_ms: 10_000,
        ..ClaudeConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([
        (
            "AI6_FAKE_ARGS".to_owned(),
            args.to_string_lossy().into_owned(),
        ),
        (
            "ANTHROPIC_AUTH_TOKEN".to_owned(),
            "fake-check-key-0451".to_owned(),
        ),
    ]);
    let answer = handler
        .check_model(environment, model.map(str::to_owned))
        .unwrap();
    let given = std::fs::read_to_string(&args).unwrap_or_default();
    (answer, given)
}

#[cfg(unix)]
#[test]
fn a_model_that_answers_its_one_line_is_there_and_is_asked_by_name_for_one_turn() {
    let (answer, given) = checked(
        r#"echo '{"type":"result","subtype":"success","is_error":false,"result":"ready"}'"#,
        Some("local-27b"),
    );
    assert_eq!(answer, None);
    assert!(given.contains("--model local-27b"), "{given}");
    assert!(given.contains("--max-turns 1"), "{given}");
}

#[cfg(unix)]
#[test]
fn a_model_that_errors_or_never_answers_is_missing_and_the_reason_repeats_nothing_it_said() {
    let (answer, _) = checked(
        r#"echo "{\"type\":\"result\",\"is_error\":true,\"result\":\"bad key $ANTHROPIC_AUTH_TOKEN\"}""#,
        None,
    );
    let reason = answer.expect("an error result is a missing model");
    assert!(!reason.contains("fake-check-key-0451"), "{reason}");
    assert!(!reason.contains("bad key"), "{reason}");
    // No result line: the harness ends, and the reason says so.
    let (answer, _) = checked("exit 0", None);
    assert!(answer.unwrap().contains("ended without answering"));
}

#[test]
fn the_one_line_is_a_stream_json_user_message() {
    let line = serde_json::to_value(UserLine::new("hello")).unwrap();
    assert_eq!(
        line,
        json!({"type": "user", "message": {"role": "user", "content": "hello"}})
    );
}
