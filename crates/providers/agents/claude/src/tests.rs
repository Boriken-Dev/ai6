//! Tests of the handler: what several topics share; the rest by topic in `tests/`.

use super::*;
use ai6::directorates::q::terminal::{ExitInfo, READ_TIMED_OUT, STREAM_COLS, Spec, TerminalRun};
use ai6::guatiao::{FromValue, ToValue};
use std::collections::VecDeque;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

mod assistant;
mod clearance;
mod context;
mod events;
mod gate;
mod launch;
mod models;
mod overlays;
mod own_turns;
mod quota;
mod resume;
mod web;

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

    fn spawn(&self, value: &ai6::guatiao::Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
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
    let own = std::env::var("CLAUDE_FIXTURE_OWN_TURN").ok();
    let mut held = Value::Null;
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
            if own.as_deref() == Some("stopped") {
                let line = match message.pointer("/request/subtype").and_then(Value::as_str) {
                    Some("cancel_async_message") => json!({"type":"command_lifecycle",
                        "command_uuid":held,"state":"cancelled","session_id":run_id}),
                    Some("interrupt") => json!({"type":"result","subtype":"error_during_execution",
                        "is_error":true,"terminal_reason":"aborted_streaming","session_id":run_id,
                        "origin":{"kind":"task-notification"}}),
                    _ => continue,
                };
                writeln!(stdout, "{line}").unwrap();
                stdout.flush().unwrap();
            }
            continue;
        }
        if let (Some(own), false) = (own.as_deref(), initialized) {
            initialized = true;
            held = message["uuid"].clone();
            for line in own_turn_lines(own, &run_id, &held) {
                writeln!(stdout, "{line}").unwrap();
            }
            stdout.flush().unwrap();
            if own == "stopped" {
                continue;
            }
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
            json!({"type":"result","session_id":run_id,"result":text,
                "user_message_uuids":[message["uuid"]]})
        )
        .unwrap();
        stdout.flush().unwrap();
    }
}

/// What a turn Claude Code begins by itself says before a result ends it.
const OWN_WORDS: &str = "the build in the background is over";

/// The lines Claude Code 2.1.358 writes when the first message `uuid` finds it in a turn of its own (the end of a
/// background task): the message is queued, the own turn ends in a `result` that names no message, and only then does
/// the message start. `kind` is how the own turn ends: with `words`, `empty`, in an `error`, or not until it is
/// `stopped`.
fn own_turn_lines(kind: &str, run_id: &str, uuid: &Value) -> Vec<Value> {
    let origin = json!({"kind": "task-notification"});
    let mut lines = vec![
        json!({"type":"command_lifecycle","command_uuid":uuid,"state":"queued","session_id":run_id}),
        json!({"type":"system","subtype":"init","session_id":run_id,
            "capabilities":["msg_lifecycle_v1"]}),
    ];
    if matches!(kind, "words" | "stopped") {
        lines.push(json!({"type":"assistant","session_id":run_id,
            "message":{"content":[{"type":"text","text":OWN_WORDS}]}}));
    }
    let mut end = json!({"type":"result","subtype":"success","is_error":false,"session_id":run_id,
        "origin":origin,"result":if kind == "words" { OWN_WORDS } else { "" },
        "usage":{"input_tokens":3,"output_tokens":4}});
    if kind == "error" {
        end["subtype"] = json!("error_during_execution");
        end["is_error"] = json!(true);
        end["result"] = json!("the model did not answer");
    }
    if kind != "stopped" {
        lines.push(end);
        lines.push(
            json!({"type":"command_lifecycle","command_uuid":uuid,"state":"started",
            "session_id":run_id}),
        );
    }
    lines
}

fn read_to_completion(run: &Object<dyn AgentSession>) -> Vec<AgentEvent> {
    read_to(run, "completed")
}

/// The events of `run` up to the first of kind `last`.
fn read_to(run: &Object<dyn AgentSession>, last: &str) -> Vec<AgentEvent> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut events = Vec::new();
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if let Some(event) = run
            .next_event(remaining.as_millis().min(i64::MAX as u128) as i64)
            .unwrap()
        {
            let ended = event.kind == last;
            events.push(event);
            if ended {
                return events;
            }
        }
    }
    let kinds: Vec<_> = events.iter().map(|event| &event.kind).collect();
    panic!("fake Claude gave no {last} event: {kinds:?}")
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

    fn spawn(&self, value: &ai6::guatiao::Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
        *self.spec.lock().unwrap() = Some(Spec::from_value(value).map_err(internal)?);
        let mut run = ResumeTerminalRun::new(self.input.clone(), self.writes.clone(), false);
        run.after_clear = self.after_clear;
        Ok(run.into_object())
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

    fn spawn(&self, value: &ai6::guatiao::Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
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

fn kinds(shared: &Shared) -> Vec<String> {
    shared
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|event| event.kind.clone())
        .collect()
}

fn names(list: &str) -> Vec<&str> {
    list.split(',').collect()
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

/// A configuration read from TOML text, as the Station reads a record's settings.
fn read_config(text: &str) -> Result<ClaudeConfig, String> {
    let table: toml::Table = toml::from_str(text).map_err(|error| error.to_string())?;
    let value = ai6::provider_settings::table_value(&table)?;
    ClaudeConfig::from_value(&value).map_err(|error| error.to_string())
}

fn config(text: &str) -> ClaudeConfig {
    read_config(text).expect("the settings are valid")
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

fn flag(argv: &[String], flag: &str) -> Option<String> {
    argv.iter()
        .position(|a| a == flag)
        .map(|position| argv[position + 1].clone())
}

/// The `--settings` Claude Code is started with, parsed; `None` when none is passed.
fn settings_of(argv: &[String]) -> Option<Value> {
    flag(argv, "--settings").map(|settings| serde_json::from_str(&settings).unwrap())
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

fn files_server(deny: &[&str]) -> ai6::LoadoutMcp {
    ai6::LoadoutMcp {
        name: "files".to_owned(),
        command: vec!["mcp-files".to_owned(), "$WORKTREE".to_owned()],
        deny: deny.iter().map(|tool| (*tool).to_owned()).collect(),
        optional: false,
    }
}
