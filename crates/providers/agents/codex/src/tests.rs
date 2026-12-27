//! Tests of the handler: what several topics share; the rest by topic in `tests/`.

use super::*;
use ai6::LimitKind;
use ai6::directorates::q::terminal::{
    ExitInfo, READ_TIMED_OUT, STREAM_COLS, Spec, TerminalRun,
};
use ai6::guatiao::{FromValue, ToValue};
use std::collections::BTreeMap;

/// A Codex executable in a directory of its own, with no code-mode host beside it.
fn codex_without_a_host() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let executable = dir
        .path()
        .join(format!("codex{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&executable, "").unwrap();
    let executable = executable.to_string_lossy().into_owned();
    (dir, executable)
}

/// A thread given the shell and the MCP tools runs them through `exec`, which needs the host:
/// Codex at a path with none beside it is refused at the start, naming both paths, and the
/// answer-only thread with every tool switched off is not.
#[test]
fn a_thread_that_needs_code_mode_is_refused_when_no_host_sits_beside_codex() {
    let (dir, executable) = codex_without_a_host();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: executable.clone(),
        ..CodexConfig::default()
    })
    .unwrap();
    assert_eq!(
        handler.companion_programs().unwrap(),
        [CODE_MODE_HOST_PROGRAM]
    );
    let mut field = answer_only_start(BTreeMap::new());
    field.answer_only = false;
    field.clearance = "field".to_owned();
    let terminal = ProcessTerminal::new();
    let refused = handler
        .start(field, terminal.clone().into_object())
        .err()
        .unwrap_or_else(|| panic!("a thread with no tool host was started"));
    let said = refused.to_string();
    let host = dir.path().join(format!(
        "{CODE_MODE_HOST_PROGRAM}{}",
        std::env::consts::EXE_SUFFIX
    ));
    let shown = |path: &std::path::Path| {
        ai6::directorates::section_00::programs::path_text(
            &ai6::directorates::section_00::programs::canonical(path),
        )
    };
    assert!(
        said.contains(&shown(std::path::Path::new(&executable)))
            && said.contains(&shown(&host)),
        "{said}"
    );
    assert!(
        terminal.specs.lock().unwrap().is_empty(),
        "nothing was started"
    );
    // With the host there it is let through; an answer-only thread needs none.
    let environment = BTreeMap::new();
    assert!(refuse_without_installation(&executable, &environment, false).is_ok());
    assert!(refuse_without_installation(&executable, &environment, true).is_err());
    std::fs::write(&host, "").unwrap();
    assert!(refuse_without_installation(&executable, &environment, true).is_ok());
}

/// A Codex package keeps its executable and code-mode host in `bin/`, and beside that its
/// `codex-package.json`, the exec server that file names and, on Linux, `codex-resources/bwrap`.
/// A package that lacks one is refused at the start naming it, and so is it reported to the
/// Station's health and `ai6 config check` ([`CodexHandler::companion_files`]); an executable in
/// no package is judged by none of them.
#[test]
fn a_package_that_lacks_a_file_it_needs_is_refused_naming_each() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let exe = std::env::consts::EXE_SUFFIX;
    let executable = bin.join(format!("codex{exe}"));
    for name in ["codex", CODE_MODE_HOST_PROGRAM, "codex-exec-server"] {
        std::fs::write(bin.join(format!("{name}{exe}")), "").unwrap();
    }
    let given = executable.to_string_lossy().into_owned();
    let environment = BTreeMap::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: given.clone(),
        ..CodexConfig::default()
    })
    .unwrap();
    // Not a package: nothing above `bin/` names one.
    assert!(installation_files(&executable).is_empty());
    assert!(refuse_without_installation(&given, &environment, true).is_ok());
    // A package's directories are there, its files are not.
    std::fs::create_dir_all(root.join(RESOURCES_DIR)).unwrap();
    let refused = refuse_without_installation(&given, &environment, true)
        .expect_err("the package has no codex-package.json")
        .to_string();
    assert!(refused.contains(PACKAGE_FILE), "{refused}");
    let listed = handler.companion_files(given.clone()).unwrap().join("\n");
    assert!(listed.contains(PACKAGE_FILE), "{listed}");
    // Its manifest names the exec server, which is missing, and on Linux `bwrap` is too.
    std::fs::write(
        root.join(PACKAGE_FILE),
        r#"{"execServer":"bin/codex-exec-server-gone","resourcesDir":"codex-resources"}"#,
    )
    .unwrap();
    let refused = refuse_without_installation(&given, &environment, true)
        .expect_err("the exec server is gone")
        .to_string();
    assert!(
        refused.contains("codex-exec-server-gone") && !refused.contains(PACKAGE_FILE),
        "{refused}"
    );
    if cfg!(target_os = "linux") {
        assert!(refused.contains("bwrap"), "{refused}");
        std::fs::write(root.join(RESOURCES_DIR).join("bwrap"), "").unwrap();
    }
    std::fs::write(
        root.join(PACKAGE_FILE),
        format!(r#"{{"execServer":"bin/codex-exec-server{exe}"}}"#),
    )
    .unwrap();
    assert!(refuse_without_installation(&given, &environment, true).is_ok());
    // A thread with every tool switched off needs none of it.
    std::fs::remove_file(root.join(PACKAGE_FILE)).unwrap();
    assert!(refuse_without_installation(&given, &environment, false).is_ok());
}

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

#[test]
fn the_app_server_never_resumes_into_an_unconfirmed_environment() {
    let settings = session_settings(&CodexConfig::default());
    assert!(!settings.resume_unconfirmed_environment);
}

fn web_search_of(
    environment: &std::collections::BTreeMap<String, String>,
    web: &RunNetwork,
) -> Vec<String> {
    let argv = app_server_argv("codex", environment, web);
    argv.windows(2)
        .filter(|pair| pair[0] == "-c" && pair[1].starts_with("web_search="))
        .map(|pair| pair[1].clone())
        .collect()
}

fn web_of(policy: &str, hosts: &[&str]) -> RunNetwork {
    RunNetwork {
        policy: serde_json::from_value(policy.into()).unwrap(),
        allowed_hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
        ..RunNetwork::default()
    }
}

/// `denied`, `limited` and `open` give `disabled`, `disabled` and `live`: a search takes no host
/// list, so `limited` has none, and a thread with no policy of its own has none either.
#[test]
fn a_missions_web_policy_sets_codex_web_search() {
    let none = std::collections::BTreeMap::new();
    for (web, expected) in [
        (RunNetwork::default(), "disabled"),
        (web_of("denied", &[]), "disabled"),
        (web_of("limited", &["docs.example.com"]), "disabled"),
        (web_of("open", &[]), "live"),
    ] {
        assert_eq!(
            web_search_of(&none, &web),
            [format!("web_search=\"{expected}\"")],
            "{web:?}"
        );
    }
}

#[test]
fn a_trial_has_web_search_off_whatever_its_policy() {
    let trial =
        std::collections::BTreeMap::from([("AI6_TRIAL_MAX_TURNS".to_owned(), "2".to_owned())]);
    assert_eq!(
        web_search_of(&trial, &web_of("open", &[])),
        ["web_search=\"disabled\""]
    );
}

#[test]
fn a_threads_rollout_is_found_under_codex_home() {
    let home = tempfile::tempdir().unwrap();
    let day = home.path().join("runs").join("2026").join("11").join("04");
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
fn codexs_usage_is_read_with_no_turn_and_a_codex_that_cannot_run_is_an_error_not_an_empty_report()
 {
    let config = CodexConfig {
        executable: "ai6-no-such-codex".to_owned(),
        ..CodexConfig::default()
    };
    let handler = CodexHandler::try_from(config).unwrap();
    let support = handler.usage_support().unwrap();
    assert!(!support.needs_turn && !support.needs_session);
    assert_eq!(support.sources, [UsageSource::Reported]);
    assert!(handler.usage(Default::default()).is_err());
}

#[test]
fn the_models_codex_lists_are_read_from_model_list_and_hidden_ones_are_left_out() {
    let answer = json!({"id": 2, "result": {"data": [
        {"id": "gpt-6.1-sol", "model": "gpt-6.1-sol", "displayName": "GPT-6.1-Sol",
         "description": "Latest workhorse model", "hidden": false, "isDefault": true,
         "supportedReasoningEfforts": [
             {"reasoningEffort": "low", "description": "Fast"},
             {"reasoningEffort": "high", "description": "Deep"}]},
        {"id": "internal", "model": "internal", "hidden": true},
        {"id": "gpt-6-astra", "displayName": "Astra",
         "supportedReasoningEfforts": [{"reasoningEffort": "high"}, {"reasoningEffort": "xhigh"}]}
    ]}});
    let models = models_of(&Reply::deserialize(answer).unwrap());
    let listed = models.value().expect("the models are known");
    let ids: Vec<_> = listed.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["gpt-6.1-sol", "gpt-6-astra"]);
    assert_eq!(listed[0].name.as_deref(), Some("GPT-6.1-Sol"));
    assert_eq!(listed[0].efforts, ["low", "high"]);
    let efforts = efforts_of(&models);
    let ids: Vec<_> = efforts
        .value()
        .unwrap()
        .iter()
        .map(|choice| choice.id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["low", "high", "xhigh"],
        "each once, in order of appearance"
    );
}

#[test]
fn an_answer_without_data_is_unknown_never_empty() {
    let answer = json!({"id": 2, "error": {"code": -32601, "message": "no such method"}});
    let models = models_of(&Reply::deserialize(answer).unwrap());
    assert!(
        matches!(&models, Answer::Unknown { reason } if !reason.is_empty()),
        "{models:?}"
    );
    assert!(matches!(efforts_of(&models), Answer::Unknown { .. }));
}

#[test]
fn the_threads_codex_lists_are_sessions_and_a_next_page_says_the_list_is_cut() {
    let answer = json!({"id": 3, "result": {"data": [
        {"id": "0195-a", "preview": "Fix the leak", "cwd": "/work", "updatedAt": 1770000000},
        {"id": "0195-b", "name": "Named", "preview": "ignored", "updatedAt": "2026-11-01T10:00:00Z"},
        {"preview": "no id: not a session"}
    ], "nextCursor": "more"}});
    let sessions = sessions_of(&ThreadList::deserialize(answer).unwrap(), Some("0.166.0"));
    let list = sessions.value().expect("the threads are known");
    assert_eq!(list.sessions.len(), 2);
    assert_eq!(list.sessions[0].title.as_deref(), Some("Fix the leak"));
    assert_eq!(list.sessions[0].directory.as_deref(), Some("/work"));
    assert_eq!(list.sessions[0].updated_at.as_deref(), Some("1770000000"));
    assert_eq!(list.sessions[1].title.as_deref(), Some("Named"));
    assert!(list.incomplete.is_some());

    let answer = json!({"id": 3, "result": {"data": [], "nextCursor": null}});
    let whole = sessions_of(&ThreadList::deserialize(answer).unwrap(), None);
    assert_eq!(whole.value().unwrap().incomplete, None);
}

#[test]
fn a_codex_that_does_not_list_threads_is_unknown_with_its_version() {
    let refused =
        json!({"error": {"code": -32600, "message": "unknown variant `thread/list`"}});
    let sessions = sessions_of(&ThreadList::deserialize(refused).unwrap(), Some("0.100.0"));
    match sessions {
        Answer::Unknown { reason } => {
            assert!(reason.contains("Codex 0.100.0"), "{reason}");
            assert!(reason.contains("unknown variant"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_codex_has_no_such_thing_as_is_declared_and_its_modes_are_the_adapters() {
    let options = start_options_of(
        Answer::known(vec![ModelInfo {
            id: "m".to_owned(),
            name: None,
            description: None,
            efforts: vec!["low".to_owned()],
        }]),
        Answer::NotSupported,
    );
    assert_eq!(options.config, Answer::NotSupported);
    let modes: Vec<_> = options
        .modes
        .value()
        .unwrap()
        .iter()
        .map(|choice| choice.id.as_str())
        .collect();
    assert_eq!(modes, ["manual", "accept_edits", "auto", "plan", "bypass"]);
    assert_eq!(options.sessions, Answer::NotSupported);
    assert!(options.efforts.is_known());
}

#[test]
fn a_codex_that_cannot_run_has_unknown_models_efforts_and_sessions_and_its_declared_modes() {
    let config = CodexConfig {
        executable: "ai6-no-such-codex".to_owned(),
        ..CodexConfig::default()
    };
    let options = CodexHandler::try_from(config)
        .unwrap()
        .start_options(Default::default())
        .unwrap();
    assert!(
        matches!(options.models, Answer::Unknown { .. }),
        "{options:?}"
    );
    assert!(matches!(options.efforts, Answer::Unknown { .. }));
    assert!(matches!(options.sessions, Answer::Unknown { .. }));
    assert!(options.modes.is_known());
    assert_eq!(options.config, Answer::NotSupported);
}

/// Against the real Codex on this machine, with an empty `CODEX_HOME`, no login and no
/// network: the app server answers `model/list` from its own catalog. Run with
/// `AI6_TEST_LIVE_HARNESSES=1`.
#[test]
#[ignore = "needs Codex installed; set AI6_TEST_LIVE_HARNESSES=1 and run with --ignored"]
fn live_codex_lists_models_with_no_login_and_no_turn() {
    assert!(
        std::env::var_os("AI6_TEST_LIVE_HARNESSES").is_some(),
        "set AI6_TEST_LIVE_HARNESSES=1"
    );
    let home = tempfile::tempdir().unwrap();
    let environment = BTreeMap::from([
        ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
        (
            "SYSTEMROOT".to_owned(),
            std::env::var("SYSTEMROOT").unwrap_or_default(),
        ),
        ("HOME".to_owned(), home.path().display().to_string()),
        ("USERPROFILE".to_owned(), home.path().display().to_string()),
        ("APPDATA".to_owned(), home.path().display().to_string()),
        ("LOCALAPPDATA".to_owned(), home.path().display().to_string()),
        (
            "CODEX_HOME".to_owned(),
            home.path().join(".codex").display().to_string(),
        ),
        ("HTTPS_PROXY".to_owned(), "http://127.0.0.1:9".to_owned()),
    ]);
    std::fs::create_dir_all(home.path().join(".codex")).unwrap();
    let handler = CodexHandler::try_from(CodexConfig::default()).unwrap();
    let options = handler.start_options(environment).unwrap();
    let models = options
        .models
        .value()
        .unwrap_or_else(|| panic!("{options:?}"));
    assert!(!models.is_empty(), "{options:?}");
    assert!(
        options.sessions.is_known(),
        "thread/list answers with no login: {options:?}"
    );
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
    /// The command word of each command run through `spawn_private`.
    private: Arc<Mutex<Vec<String>>>,
}

impl ProcessTerminal {
    fn new() -> Self {
        Self {
            specs: Arc::new(Mutex::new(Vec::new())),
            private: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl AgentTerminal for ProcessTerminal {
    fn spawn_private(
        &self,
        value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        let spec = Spec::from_value(value).map_err(internal)?;
        self.private.lock().unwrap().push(spec.argv[1].clone());
        self.spawn(value)
    }

    fn spawn(
        &self,
        value: &ai6::guatiao::Value,
    ) -> Result<Object<dyn TerminalRun>, ProviderError> {
        let spec = Spec::from_value(value).map_err(internal)?;
        self.specs.lock().unwrap().push(spec.clone());

        let mut child = Command::new(std::env::current_exe().map_err(internal)?)
            .args(["--exact", "tests::fake_codex_child", "--nocapture"])
            .env("AI6_FAKE_CODEX_CHILD", "1")
            .env("AI6_FAKE_CODEX_ARGV", spec.argv[1..].join("\u{1f}"))
            .envs(spec.env.unwrap_or_default())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(internal)?;
        let stdin = child.stdin.take().ok_or_else(|| {
            refuse(
                Status::GUATIAO_ERR_INTERNAL,
                "fake Codex stdin is unavailable",
            )
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            refuse(
                Status::GUATIAO_ERR_INTERNAL,
                "fake Codex stdout is unavailable",
            )
        })?;
        let (sender, receiver) = mpsc::channel();
        // The tool check's commands get everything, libtest's lines included.
        let json_only = spec
            .argv
            .get(1)
            .is_some_and(|command| command == "app-server");
        thread::spawn(move || forward_json_lines(stdout, sender, json_only));

        Ok(ProcessTerminalRun {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            receiver: Mutex::new(receiver),
            pending: Mutex::new(std::collections::VecDeque::new()),
        }
        .into_object())
    }
}

/// Marks where a fake tool-check command's own output starts and ends.
const FAKE_BEGIN: &str = "AI6-FAKE-OUTPUT-BEGIN";
const FAKE_END: &str = "AI6-FAKE-OUTPUT-END";

/// Hands over the fake app server's JSON lines, or with `json_only` false a tool-check
/// command's output between [`FAKE_BEGIN`] and [`FAKE_END`].
fn forward_json_lines(mut stdout: impl Read, sender: mpsc::Sender<Vec<u8>>, json_only: bool) {
    let mut reader = BufReader::new(&mut stdout);
    let mut line = Vec::new();
    let mut inside = false;
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) if !json_only => {
                let text = String::from_utf8_lossy(&line);
                if text.trim() == FAKE_BEGIN {
                    inside = true;
                } else if text.trim() == FAKE_END
                    || (inside && sender.send(line.clone()).is_err())
                {
                    return;
                }
            }
            Ok(_) if serde_json::from_slice::<Value>(&line).is_ok() => {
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
    pending: Mutex<std::collections::VecDeque<u8>>,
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

    fn exit_status(&self, _timeout_ms: i64) -> Result<ai6::guatiao::Value, ProviderError> {
        Err(refuse(
            Status::GUATIAO_ERR_INTERNAL,
            "process fixture does not expose exit metadata",
        ))
    }
}

#[test]
fn fake_codex_child() {
    if std::env::var_os("AI6_FAKE_CODEX_CHILD").is_none() {
        return;
    }
    let argv = std::env::var("AI6_FAKE_CODEX_ARGV").unwrap_or_default();
    let argv = argv.split('\u{1f}').collect::<Vec<_>>();
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    // The tool check's commands, as Codex 0.164.0 answers them, between markers that
    // keep libtest's own lines out of what the fake terminal hands over.
    let answer = |stdout: &mut std::io::StdoutLock<'_>, output: &str| -> ! {
        writeln!(stdout, "\n{FAKE_BEGIN}\n{output}\n{FAKE_END}").unwrap();
        stdout.flush().unwrap();
        std::process::exit(0)
    };
    match argv.first().copied() {
        Some("--version") => answer(&mut stdout, "codex-cli 0.164.0"),
        Some("features") => {
            let output = std::env::var("CODEX_FIXTURE_FEATURES").unwrap_or_else(|_| {
                [
                    "code_mode_host                           stable             true",
                    "memories                                 stable             false",
                    "secret_auth_storage                      stable             true",
                    "tool_suggest                             under development  true",
                ]
                .join("\n")
            });
            answer(&mut stdout, &output)
        }
        Some("mcp") => {
            let output =
                std::env::var("CODEX_FIXTURE_MCP_LIST").unwrap_or_else(|_| "[]".to_owned());
            answer(&mut stdout, &output)
        }
        Some("debug") => {
            let output = std::env::var("CODEX_FIXTURE_PROMPT_INPUT").unwrap_or_else(|_| {
                let servers = argv
                    .iter()
                    .any(|argument| argument.starts_with("mcp_servers={moneypenny="));
                if servers {
                    "[{\"type\":\"additional_tools\",\"tools\":[{\"type\":\"namespace\",\
                         \"name\":\"mcp__moneypenny\",\"tools\":[{\"type\":\"function\",\
                         \"name\":\"board\"}]}]},{\"type\":\"message\",\"role\":\"user\",\
                         \"content\":[]}]"
                        .to_owned()
                } else {
                    "[{\"type\":\"message\",\"role\":\"user\",\"content\":[]}]".to_owned()
                }
            });
            answer(&mut stdout, &output)
        }
        _ => {}
    }
    let thread_id = std::env::var("CODEX_FIXTURE_THREAD_ID").unwrap();
    // A turn whose text is `run: COMMAND` asks the client to approve COMMAND, as the
    // app-server does before running a command, and reports the decision it receives.
    let mut asked = 900_u64;
    let mut pending = None;
    for line in std::io::stdin().lock().lines() {
        let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        // Codex answers a turn at once, with the turn's id, before it streams anything.
        if method == "turn/start"
            && let Some(id) = message.get("id")
        {
            writeln!(
                stdout,
                "{}",
                json!({"id": id, "result": {"turn": {"id": "turn-7"}}})
            )
            .unwrap();
            stdout.flush().unwrap();
        }
        if pending.is_some() && message.get("id").and_then(Value::as_u64) == pending {
            pending = None;
            let decision = message
                .pointer("/result/decision")
                .and_then(Value::as_str)
                .unwrap_or("none");
            let delta = format!("decision: {decision}");
            writeln!(
                stdout,
                "{}",
                json!({"method":"item/agentMessage/delta","params":{"delta":delta}})
            )
            .unwrap();
            if decision == "accept" {
                writeln!(stdout, "{}", json!({"method":"turn/completed","params":{}})).unwrap();
            }
            stdout.flush().unwrap();
            continue;
        }
        if method == "turn/steer" {
            assert_eq!(
                message.pointer("/params/expectedTurnId"),
                Some(&json!("turn-7"))
            );
            let text = message
                .pointer("/params/input/0/text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let delta = format!("steered: {text}");
            writeln!(
                stdout,
                "{}",
                json!({"method":"item/agentMessage/delta","params":{"delta":delta}})
            )
            .unwrap();
            writeln!(stdout, "{}", json!({"method":"turn/completed","params":{}})).unwrap();
            stdout.flush().unwrap();
            continue;
        }
        // `stdin: TEXT` asks to write to a running `cat`; `nameless` names no command.
        let text = message
            .pointer("/params/input/0/text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // `item: TYPE [SERVER]` starts a thread item of that type, as a turn using a tool.
        if method == "turn/start"
            && let Some(item) = text.strip_prefix("item: ")
        {
            let mut parts = item.split(' ');
            let kind = parts.next().unwrap_or_default();
            let server = parts.next().unwrap_or_default();
            for line in [
                json!({"method":"item/started","params":{"item":{
                    "type": kind, "id": "item-9", "server": server, "tool": "board"
                }}}),
                json!({"method":"item/agentMessage/delta","params":{"delta":"after"}}),
                json!({"method":"turn/completed","params":{}}),
            ] {
                writeln!(stdout, "{line}").unwrap();
            }
            stdout.flush().unwrap();
            continue;
        }
        let asks = if let Some(command) = text.strip_prefix("run: ") {
            Some(("command", json!(command)))
        } else if text.starts_with("stdin: ") {
            Some(("writeStdin", json!("cat")))
        } else if text == "nameless" {
            Some(("command", Value::Null))
        } else {
            None
        };
        if method == "turn/start"
            && let Some((kind, command)) = asks
        {
            asked += 1;
            pending = Some(asked);
            // The command execution item the approval is for starts first, as Codex's
            // app server announces an item before asking about it.
            writeln!(
                stdout,
                "{}",
                json!({"method":"item/started","params":{"item":{
                    "type":"commandExecution","id":"item-1","command":command
                }}})
            )
            .unwrap();
            writeln!(
                stdout,
                "{}",
                json!({
                    "id": asked,
                    "method": "item/commandExecution/requestApproval",
                    "params": {
                        "threadId": thread_id, "turnId": "turn-7", "itemId": "item-1",
                        "startedAtMs": 1_790_000_000_000_u64, "command": command,
                        "cwd": "/work", "kind": kind
                    }
                })
            )
            .unwrap();
            stdout.flush().unwrap();
            continue;
        }
        if let Some(id) = message.get("id") {
            match method {
                "initialize" => {
                    writeln!(stdout, "{}", json!({"id":id,"result":{}})).unwrap();
                    stdout.flush().unwrap();
                }
                // The driver asks for the skills once the thread is open, and waits for the
                // answer; Codex lists none here.
                "skills/list" => {
                    writeln!(stdout, "{}", json!({"id":id,"result":{"data":[]}})).unwrap();
                    stdout.flush().unwrap();
                }
                "config/read" => {
                    let config = fake_config(&argv);
                    writeln!(stdout, "{}", json!({"id":id,"result":{"config":config}}))
                        .unwrap();
                    stdout.flush().unwrap();
                }
                "thread/start" | "thread/resume" => {
                    // A required server named by `CODEX_FIXTURE_FAIL_SERVER` that does not come up
                    // ends the start, as Codex does.
                    if let Ok(name) = std::env::var("CODEX_FIXTURE_FAIL_SERVER")
                        && argv.contains(&format!("mcp_servers.{name}.required=true").as_str())
                    {
                        writeln!(
                            stdout,
                            "{}",
                            json!({"id":id,"error":{"code":-32603,"message":format!(
                                "required MCP servers failed to initialize: {name}: the server exited"
                            )}})
                        )
                        .unwrap();
                        stdout.flush().unwrap();
                        continue;
                    }
                    // Reports the thread's policy as text, for tests that check it.
                    if std::env::var_os("CODEX_FIXTURE_SHOW_POLICY").is_some() {
                        let policy = json!({
                            "sandbox": message.pointer("/params/sandbox"),
                            "approvalPolicy": message.pointer("/params/approvalPolicy"),
                            "config": message.pointer("/params/config"),
                            "developerInstructions":
                                message.pointer("/params/developerInstructions"),
                        });
                        writeln!(
                            stdout,
                            "{}",
                            json!({"method":"item/agentMessage/delta",
                                   "params":{"delta":format!("policy: {policy}")}})
                        )
                        .unwrap();
                    }
                    let config = fake_config(&argv);
                    let network = config.pointer("/permissions/ai6_assistant/network/enabled")
                        == Some(&json!(true));
                    let profile = config
                        .get("default_permissions")
                        .map(|name| json!({ "id": name }));
                    writeln!(
                        stdout,
                        "{}",
                        json!({"id":id,"result":{
                            "thread":{"id":thread_id},
                            "activePermissionProfile": profile,
                            "sandbox": {"networkAccess": network}
                        }})
                    )
                    .unwrap();
                    stdout.flush().unwrap();
                }
                _ => {}
            }
        }
        if method == "turn/start" {
            let text = message
                .pointer("/params/input/0/text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            writeln!(
                stdout,
                "{}",
                json!({"method":"item/agentMessage/delta","params":{"delta":text}})
            )
            .unwrap();
            writeln!(stdout, "{}", json!({"method":"turn/completed","params":{}})).unwrap();
            stdout.flush().unwrap();
        }
    }
}

/// The fake app server's effective configuration, as Codex 0.164.0 makes it: the sandbox
/// settings its `-c` arguments give, merged over `CODEX_FIXTURE_USER_CONFIG` (JSON standing
/// for the user's `config.toml`) table by table.
fn fake_config(argv: &[&str]) -> Value {
    fn merge(into: &mut Value, from: Value) {
        match (into, from) {
            (Value::Object(into), Value::Object(from)) => {
                for (key, value) in from {
                    merge(into.entry(key).or_insert(Value::Null), value);
                }
            }
            (slot, value) => *slot = value,
        }
    }
    let mut config = std::env::var("CODEX_FIXTURE_USER_CONFIG")
        .map(|text| serde_json::from_str(&text).unwrap())
        .unwrap_or_else(|_| json!({}));
    for pair in argv.windows(2).filter(|pair| pair[0] == "-c") {
        let sandbox = [
            "permissions.",
            "default_permissions=",
            "shell_environment_policy.",
        ];
        if sandbox.iter().any(|prefix| pair[1].starts_with(prefix)) {
            let table: toml::Table = toml::from_str(pair[1]).unwrap();
            merge(&mut config, serde_json::to_value(table).unwrap());
        }
    }
    config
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
    panic!("fake Codex did not complete the Run")
}

#[test]
fn process_run_restarts_and_resumes_with_the_same_provider_thread() {
    let terminal = ProcessTerminal::new();
    let run_id = RunId::try_new("codex-process-thread-42").unwrap();
    let environment =
        BTreeMap::from([("CODEX_FIXTURE_THREAD_ID".to_owned(), run_id.to_string())]);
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

/// A gate that holds every governed step until an approval in `approved` covers it, as
/// the Station answers through `check_approval`.
/// A repository where every name is a branch and nothing is configured.
struct Branches;

impl ai6::directorates::m::approvals::Repository for Branches {
    fn full_name(
        &self,
        _at: &ai6::directorates::m::approvals::GitContext,
        name: &str,
    ) -> Result<Option<String>, String> {
        Ok(Some(format!("refs/heads/{name}")))
    }

    fn config(
        &self,
        _at: &ai6::directorates::m::approvals::GitContext,
        _key: &str,
    ) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
}

fn approvals_gate(approved: Arc<Mutex<Vec<ai6::ActionScope>>>) -> Option<Gate> {
    Some(Arc::new(move |command, _cwd| {
        match ai6::classify(command, &Branches, 4) {
            Err(reason) => GateVerdict::Hold(reason),
            Ok(steps) => {
                let approved = approved.lock().unwrap();
                match steps
                    .iter()
                    .find(|step| !approved.iter().any(|approval| approval.covers(step)))
                {
                    None => GateVerdict::Allow,
                    Some(step) => GateVerdict::Hold(format!(
                        "call request_approval with kind {} and target {}",
                        step.kind, step.target
                    )),
                }
            }
        }
    }))
}

fn texts_until_completed(run: &Object<dyn AgentSession>) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut texts = Vec::new();
    while Instant::now() < deadline {
        if let Some(event) = run.next_event(1_000).unwrap() {
            if event.kind == "completed" {
                return texts;
            }
            texts.extend(event.text);
        }
    }
    panic!("fake Codex did not complete the turn: {texts:?}")
}

#[test]
fn a_governed_command_is_declined_until_green_ink_covers_it() {
    let approved = Arc::new(Mutex::new(Vec::new()));
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-gate-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let run = handler
        .start_gated(
            AgentStart {
                mission_id: "mission-gate".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "run: git push origin main".to_owned(),
                initial_context: Vec::new(),
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                clearance: "field".to_owned(),
                environment: BTreeMap::from([(
                    "CODEX_FIXTURE_THREAD_ID".to_owned(),
                    "codex-gate-thread".to_owned(),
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
            ProcessTerminal::new().into_object(),
            approvals_gate(approved.clone()),
        )
        .unwrap();

    let declined = texts_until_completed(&run);
    assert_eq!(declined[0], "decision: decline", "{declined:?}");
    assert!(
        declined[1].starts_with("steered: ")
            && declined[1].contains("request_approval")
            && declined[1].contains("origin:refs/heads/main"),
        "the Agent is told why: {declined:?}"
    );

    approved
        .lock()
        .unwrap()
        .push(ai6::ActionScope::try_new("push", "origin:main").unwrap());
    run.send_message(AgentMessage {
        text: "run: git push origin main".to_owned(),
    })
    .unwrap();
    assert_eq!(texts_until_completed(&run), ["decision: accept"]);

    run.send_message(AgentMessage {
        text: "run: cargo test --workspace".to_owned(),
    })
    .unwrap();
    assert_eq!(texts_until_completed(&run), ["decision: accept"]);

    // The gate cannot see what these run, so they are declined and the Agent told why.
    for (text, why) in [
        ("stdin: git push origin main", "input to a running command"),
        ("nameless", "names no command"),
    ] {
        run.send_message(AgentMessage {
            text: text.to_owned(),
        })
        .unwrap();
        let declined = texts_until_completed(&run);
        assert_eq!(declined[0], "decision: decline", "{text}: {declined:?}");
        assert!(declined[1].contains(why), "{text}: {declined:?}");
    }
    run.close().unwrap();
}

/// What a gated run answers to `stream`: the decision written back, and the events.
fn answered(stream: &[u8]) -> (Value, Vec<AgentEvent>) {
    let (run, writes) = scripted_run(
        stream,
        "/work",
        approvals_gate(Arc::new(Mutex::new(Vec::new()))),
        None,
    );
    let events = events_until_quiet(&run);
    let (decision, _) = written_decision(&writes).expect("the approval was answered");
    (decision, events)
}

fn started(command: &str) -> String {
    json!({"method":"item/started","params":{"item":{
        "type":"commandExecution","id":"item-1","command":command}}})
    .to_string()
}

fn approval(command: &str) -> String {
    json!({"id": 901, "method": COMMAND_APPROVAL, "params": {
        "threadId": "t", "turnId": "u", "itemId": "item-1",
        "command": command, "cwd": "/work", "kind": "command"}})
    .to_string()
}

#[test]
fn an_approval_is_declined_unless_read_as_written_after_its_item_started() {
    let declined_event = |events: &[AgentEvent]| {
        events
            .iter()
            .find(|event| event.kind == "declined")
            .and_then(|event| event.text.clone())
    };
    let whole = format!(
        "{}\r\n{}\r\n",
        started("cargo test"),
        approval("cargo test")
    );
    let (decision, events) = answered(whole.as_bytes());
    assert_eq!(decision, "accept", "{events:?}");

    let (decision, events) = answered(format!("{}\r\n", approval("cargo test")).as_bytes());
    assert_eq!(decision, "decline");
    assert!(
        declined_event(&events)
            .unwrap()
            .contains("no command execution item")
    );

    let other = format!(
        "{}\r\n{}\r\n",
        started("cargo build"),
        approval("cargo test")
    );
    assert_eq!(answered(other.as_bytes()).0, "decline", "another command");

    let line = approval("cargo test");
    let (head, tail) = line.split_at(line.find("cargo").unwrap());
    let broken = format!(
        "{}\r\n{head}\r\n\x1b[23;80H{tail}\r\n",
        started("cargo test")
    );
    let (decision, events) = answered(broken.as_bytes());
    assert_eq!(decision, "decline", "a line the terminal broke");
    assert!(declined_event(&events).unwrap().contains("rebuilt"));

    let inside = format!("{}\r\n{head}\x1b[?25l{tail}\r\n", started("cargo test"));
    assert_eq!(
        answered(inside.as_bytes()).0,
        "decline",
        "a control other than colour inside the line"
    );
    let colour = format!("{}\r\n{head}\x1b[0m{tail}\r\n", started("cargo test"));
    assert_eq!(answered(colour.as_bytes()).0, "accept", "colour alone");
}

/// The `item/started` and request Codex 0.164.0 sends on an `apply_patch` in a gated
/// (`approvalPolicy` untrusted) thread, field for field, for `path`.
fn file_change(path: &str, grant_root: Value) -> String {
    format!(
        "{}\r\n{}\r\n",
        json!({"method": "item/started", "params": {
            "threadId": "01a19a10-25e3-74e3-8584-f85797bbe59f",
            "turnId": "01a19a10-2834-7e90-b669-8320d3df8e45",
            "item": {
                "type": "fileChange",
                "id": "exec-43c043eb-e8cf-4952-ab6b-7f8306cf9b5e",
                "changes": [{"path": path, "kind": {"type": "add"}, "diff": "x\n"}],
                "status": "inProgress",
            },
        }}),
        json!({"method": FILE_APPROVAL, "id": 0, "params": {
            "threadId": "01a19a10-25e3-74e3-8584-f85797bbe59f",
            "turnId": "01a19a10-2834-7e90-b669-8320d3df8e45",
            "itemId": "exec-43c043eb-e8cf-4952-ab6b-7f8306cf9b5e",
            "startedAtMs": 1_793_586_113_669_u64,
            "reason": null,
            "grantRoot": grant_root,
        }}),
    )
}

/// What a gated run working in `directory` answers to `stream`, and what it told the turn.
fn answered_in(directory: &Path, stream: &str) -> (Value, String) {
    let (run, writes) = scripted_run(
        stream.as_bytes(),
        &directory.to_string_lossy(),
        approvals_gate(Arc::new(Mutex::new(Vec::new()))),
        None,
    );
    let _ = events_until_quiet(&run);
    written_decision(&writes).expect("the file change was answered, not left waiting")
}

#[test]
fn a_file_change_inside_the_working_directory_is_accepted_and_any_other_declined() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    std::fs::create_dir_all(work.join("notes")).unwrap();
    let path = |path: &Path| path.to_string_lossy().into_owned();

    let (decision, written) = answered_in(
        &work,
        &file_change(&path(&work.join("notes").join("p.md")), Value::Null),
    );
    assert_eq!(decision, "accept", "{written}");
    assert!(!written.contains("turn/steer"), "{written}");
    let (decision, _) = answered_in(
        &work,
        &file_change(
            &path(&work.join("new").join("deep").join("p.md")),
            Value::Null,
        ),
    );
    assert_eq!(decision, "accept", "a directory the change makes");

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
        let (decision, written) = answered_in(&work, &stream);
        assert_eq!(decision, "decline", "{why}");
        assert!(written.contains("turn/steer"), "{why}: the Agent is told");
    }

    let unseen = json!({"method": FILE_APPROVAL, "id": 0, "params": {
        "threadId": "t", "turnId": "u", "itemId": "never-started",
        "reason": null, "grantRoot": null}});
    let (decision, _) = answered_in(&work, &format!("{unseen}\r\n"));
    assert_eq!(decision, "decline", "no item started");
}

/// A loadout whose sandbox writes only in the worktree and has no network.
fn sandboxed_loadout() -> RunLoadout {
    RunLoadout {
        sandbox: Some(ai6::directorates::section_00::loadout::LoadoutSandbox {
            name: "tight".to_owned(),
            read_write: vec!["$WORKTREE".to_owned()],
            read_only: Vec::new(),
            network: Vec::new(),
        }),
        ..RunLoadout::default()
    }
}

/// What a gated run of `config` with `loadout` answers to `stream`: the decision, what was
/// written back, and the events.
fn answered_under(
    config: &CodexConfig,
    loadout: &RunLoadout,
    stream: &str,
    directory: &str,
) -> (Value, String, Vec<AgentEvent>) {
    let (run, writes) = scripted_run_under(
        stream.as_bytes(),
        directory,
        approvals_gate(Arc::new(Mutex::new(Vec::new()))),
        None,
        config.refuses_escalation(loadout),
    );
    let events = events_until_quiet(&run);
    let (decision, written) = written_decision(&writes).expect("the approval was answered");
    (decision, written, events)
}

#[test]
fn an_escalation_under_a_loadout_sandbox_is_declined_by_default() {
    let config = CodexConfig::default();
    assert_eq!(
        config.escalation_under_sandbox,
        EscalationUnderSandbox::Refuse
    );
    assert!(!config.refuses_escalation(&RunLoadout::default()));

    let command = format!(
        "{}\r\n{}\r\n",
        started("cargo test"),
        approval("cargo test")
    );
    let (decision, written, events) =
        answered_under(&config, &RunLoadout::default(), &command, "/work");
    assert_eq!(decision, "accept", "no sandbox: green ink decides");
    assert!(
        events
            .iter()
            .all(|event| event.kind != "codex.escalation_declined")
    );
    assert!(!written.contains("turn/steer"), "{written}");

    let (decision, written, events) =
        answered_under(&config, &sandboxed_loadout(), &command, "/work");
    assert_eq!(decision, "decline", "a command green ink would allow");
    let recorded = events
        .iter()
        .find(|event| event.kind == "codex.escalation_declined")
        .and_then(|event| event.text.clone())
        .expect("the timeline records the declined escalation");
    assert!(recorded.contains("cargo test"), "{recorded}");
    assert!(
        written.contains("turn/steer"),
        "the Agent is told: {written}"
    );

    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let inside = work.join("p.md").to_string_lossy().into_owned();
    let change = file_change(&inside, Value::Null);
    let directory = work.to_string_lossy().into_owned();
    let (decision, _, _) = answered_under(&config, &RunLoadout::default(), &change, &directory);
    assert_eq!(
        decision, "accept",
        "no sandbox: an edit inside the directory"
    );
    let (decision, _, events) =
        answered_under(&config, &sandboxed_loadout(), &change, &directory);
    assert_eq!(decision, "decline", "a file change under the sandbox");
    assert!(events.iter().any(|event| {
        event.kind == "codex.escalation_declined"
            && event
                .text
                .as_deref()
                .is_some_and(|text| text.contains("p.md"))
    }));
}

#[test]
fn escalation_under_sandbox_allow_asks_green_ink() {
    let config = CodexConfig {
        escalation_under_sandbox: EscalationUnderSandbox::Allow,
        ..CodexConfig::default()
    };
    assert!(!config.refuses_escalation(&sandboxed_loadout()));
    let allowed = format!(
        "{}\r\n{}\r\n",
        started("cargo test"),
        approval("cargo test")
    );
    let (decision, _, events) =
        answered_under(&config, &sandboxed_loadout(), &allowed, "/work");
    assert_eq!(decision, "accept", "green ink allows it");
    assert!(
        events
            .iter()
            .all(|event| event.kind != "codex.escalation_declined")
    );

    let push = format!(
        "{}\r\n{}\r\n",
        started("git push origin main"),
        approval("git push origin main")
    );
    let (decision, written, events) =
        answered_under(&config, &sandboxed_loadout(), &push, "/work");
    assert_eq!(
        decision, "decline",
        "green ink holds a push it has no approval for"
    );
    assert!(
        written.contains("request_approval"),
        "green ink was asked: {written}"
    );
    assert!(
        events
            .iter()
            .all(|event| event.kind != "codex.escalation_declined")
    );
}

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
fn a_thread_held_to_its_plan_changes_no_file_and_one_at_desk_or_field_may() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let inside = file_change(&work.join("p.md").to_string_lossy(), Value::Null);
    let answered = |reads_only: bool| {
        let (run, writes) = scripted_run(
            inside.as_bytes(),
            &work.to_string_lossy(),
            None,
            restriction(false, None, Some(&BTreeMap::new()), reads_only),
        );
        let events = events_until_quiet(&run);
        (written_decision(&writes).map(|written| written.0), events)
    };
    let (decision, events) = answered(true);
    assert_ne!(decision, Some(json!("accept")), "{events:?}");
    assert!(
        events.iter().any(|event| event.kind == "failed"),
        "a patch ends a thread held to its plan: {events:?}"
    );
    assert_eq!(
        answered(false).0,
        Some(json!("accept")),
        "after the pass it may"
    );
    assert!(
        held_to_desk(ai6::READ_CLEARANCE, false, None),
        "and it never runs a command"
    );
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

fn cable() -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:1/mcp".to_owned(),
        ),
        ("AI6_CABLE_MCP_TOKEN".to_owned(), "token".to_owned()),
    ])
}

/// The `-c` values of a list of arguments, with the working directory's `projects` entry left
/// out, since it holds a path.
fn settings(arguments: &[String]) -> Vec<&str> {
    arguments
        .iter()
        .filter(|argument| *argument != "-c" && !argument.starts_with("projects="))
        .map(String::as_str)
        .collect()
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
    include_str!("../tests/fixtures/codex-0.164.0/prompt-input-desk.json");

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
fn a_gated_run_asks_before_every_untrusted_command() {
    let cable = std::collections::BTreeMap::from([
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:1/mcp".to_owned(),
        ),
        ("AI6_CABLE_MCP_TOKEN".to_owned(), "token".to_owned()),
    ]);
    let mut params = ThreadPolicy::default();
    set_approval_policy(&mut params, &cable, false, Scripts::None, false);
    assert_eq!(params.approval_policy, Some("untrusted"));

    let mut params = ThreadPolicy::default();
    set_approval_policy(&mut params, &cable, true, Scripts::None, false);
    assert_eq!(
        params.sandbox,
        Some("read-only"),
        "answer-only wins over the gate"
    );
    assert_eq!(params.approval_policy, Some("never"));
    assert_eq!(
        params.config,
        Some(ThreadConfig {
            web_search: "disabled"
        })
    );

    let mut remote = cable.clone();
    remote.insert(
        "AI6_THEATER_MCP_URL".to_owned(),
        "http://127.0.0.1:2/mcp".to_owned(),
    );
    remote.insert("AI6_THEATER_MCP_TOKEN".to_owned(), "theater".to_owned());
    let mut params = ThreadPolicy::default();
    set_approval_policy(&mut params, &remote, false, Scripts::None, false);
    assert_eq!(
        params.approval_policy,
        Some("never"),
        "the Station gates the Theater tools"
    );

    let mut params = ThreadPolicy::default();
    set_approval_policy(
        &mut params,
        &std::collections::BTreeMap::new(),
        false,
        Scripts::None,
        false,
    );
    assert_eq!(
        params,
        ThreadPolicy::default(),
        "no gate, Codex's own policy"
    );
}

/// How a scripted app server's output ends once everything scripted was read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// Never: the terminal keeps its output open.
    Open,
    /// The terminal closes its output.
    Eof,
    /// The program exits with this code and the terminal keeps its output open.
    Exited(i64),
}

/// A terminal whose app server answers by script: the n-th request written (a message with an
/// id and a method) releases the n-th chunk of output, and the request `handshake` releases
/// every chunk left, so a stream is read only once the driver is waiting for it.
struct ScriptedTerminal {
    spec: Arc<Mutex<Option<Spec>>>,
    chunks: Vec<Vec<u8>>,
    handshake: usize,
    ending: Ending,
    writes: Arc<Mutex<Vec<u8>>>,
    killed: Arc<AtomicBool>,
}

impl ScriptedTerminal {
    fn new(chunks: Vec<Vec<u8>>, handshake: usize) -> Self {
        Self {
            spec: Arc::new(Mutex::new(None)),
            chunks,
            handshake,
            ending: Ending::Open,
            writes: Arc::new(Mutex::new(Vec::new())),
            killed: Arc::new(AtomicBool::new(false)),
        }
    }

    fn ending(mut self, ending: Ending) -> Self {
        self.ending = ending;
        self
    }
}

impl AgentTerminal for ScriptedTerminal {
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
        Ok(ScriptedRun {
            script: Mutex::new(Script {
                output: VecDeque::new(),
                chunks: self.chunks.iter().cloned().collect(),
                requests: 0,
            }),
            arrived: Condvar::new(),
            handshake: self.handshake,
            ending: self.ending,
            writes: self.writes.clone(),
            killed: self.killed.clone(),
        }
        .into_object())
    }
}

struct Script {
    output: VecDeque<u8>,
    chunks: VecDeque<Vec<u8>>,
    requests: usize,
}

struct ScriptedRun {
    script: Mutex<Script>,
    arrived: Condvar,
    handshake: usize,
    ending: Ending,
    writes: Arc<Mutex<Vec<u8>>>,
    killed: Arc<AtomicBool>,
}

impl TerminalRun for ScriptedRun {
    fn pid(&self) -> i64 {
        8
    }

    fn read(&self, dst: &mut [u8], timeout_ms: i64) -> Result<i64, ProviderError> {
        let mut script = self.script.lock().unwrap();
        if script.output.is_empty() {
            script = self
                .arrived
                .wait_timeout(script, Duration::from_millis(timeout_ms.max(0) as u64))
                .unwrap()
                .0;
        }
        if script.output.is_empty() {
            let finished = script.chunks.is_empty() && script.requests > 0;
            return Ok(if self.ending == Ending::Eof && finished {
                0
            } else {
                READ_TIMED_OUT
            });
        }
        let count = dst.len().min(script.output.len());
        for byte in &mut dst[..count] {
            *byte = script.output.pop_front().unwrap();
        }
        Ok(count as i64)
    }

    fn write(&self, data: &[u8]) -> Result<(), ProviderError> {
        self.writes.lock().unwrap().extend_from_slice(data);
        for line in data.split(|byte| *byte == b'\n') {
            let Ok(message) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            if message.get("id").is_none() || message.get("method").is_none() {
                continue;
            }
            let mut script = self.script.lock().unwrap();
            script.requests += 1;
            let released = if script.requests >= self.handshake {
                script.chunks.drain(..).collect::<Vec<_>>()
            } else {
                script.chunks.pop_front().into_iter().collect()
            };
            for chunk in released {
                script.output.extend(chunk);
            }
            self.arrived.notify_all();
        }
        Ok(())
    }

    fn resize(&self, _rows: i64, _cols: i64) -> Result<(), ProviderError> {
        Ok(())
    }

    fn kill(&self) -> Result<(), ProviderError> {
        self.killed.store(true, Ordering::Release);
        Ok(())
    }

    fn exit_status(&self, _timeout_ms: i64) -> Result<ai6::guatiao::Value, ProviderError> {
        let script = self.script.lock().unwrap();
        match self.ending {
            Ending::Exited(code)
                if script.requests > 0
                    && script.chunks.is_empty()
                    && script.output.is_empty() =>
            {
                ExitInfo {
                    running: false,
                    code: Some(code),
                    signal: None,
                }
                .to_value()
                .map_err(internal)
            }
            Ending::Exited(_) => ExitInfo {
                running: true,
                code: None,
                signal: None,
            }
            .to_value()
            .map_err(internal),
            _ => Err(refuse(Status::GUATIAO_ERR_INTERNAL, "unused in this test")),
        }
    }
}

/// A run on a scripted app server that opens a thread, takes a turn, and then writes `stream`;
/// what it wrote back is in the second value.
fn scripted_run(
    stream: &[u8],
    directory: &str,
    gate: Option<Gate>,
    restriction: Option<Restriction>,
) -> (CodexRun, Arc<Mutex<Vec<u8>>>) {
    scripted_run_under(stream, directory, gate, restriction, false)
}

/// [`scripted_run`] on a thread whose approval requests are `escalation_refused` or not.
fn scripted_run_under(
    stream: &[u8],
    directory: &str,
    gate: Option<Gate>,
    restriction: Option<Restriction>,
    escalation_refused: bool,
) -> (CodexRun, Arc<Mutex<Vec<u8>>>) {
    let mut turn = b"{\"id\":4,\"result\":{\"turn\":{\"id\":\"u\"}}}\n".to_vec();
    turn.extend_from_slice(stream);
    let terminal = ScriptedTerminal::new(
        vec![
            b"{\"id\":1,\"result\":{}}\n".to_vec(),
            b"{\"id\":2,\"result\":{\"thread\":{\"id\":\"t\"}}}\n".to_vec(),
            b"{\"id\":3,\"result\":{\"data\":[]}}\n".to_vec(),
            turn,
        ],
        4,
    );
    let writes = terminal.writes.clone();
    let config = CodexConfig::default();
    let run = open(Opening {
        config: &config,
        terminal: terminal.into_object(),
        cwd: directory,
        environment: &BTreeMap::new(),
        mode: Mode {
            config: &config,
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
        gate,
        restriction,
        profile: None,
        loadout_overrides: Vec::new(),
        escalation_refused,
        home: None,
    })
    .unwrap();
    run.send_message(AgentMessage {
        text: "go".to_owned(),
    })
    .unwrap();
    (run, writes)
}

/// Every event the run tells until it has been quiet for a moment.
fn events_until_quiet(run: &CodexRun) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    while let Ok(Some(event)) = run.next_event(400) {
        events.push(event);
    }
    events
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

/// The decision the app server was sent, once it has been.
fn written_decision(writes: &Arc<Mutex<Vec<u8>>>) -> Option<(Value, String)> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
        if let Some(decision) = written
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find_map(|message| message.pointer("/result/decision").cloned())
        {
            // What follows a decision (the steer) is written in the same moment.
            std::thread::sleep(Duration::from_millis(100));
            let written = String::from_utf8(writes.lock().unwrap().clone()).unwrap();
            return Some((decision, written));
        }
        if Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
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

fn usage(last: u64) -> Value {
    json!({"method": "thread/tokenUsage/updated", "params": {
        "threadId": "codex-thread-42", "turnId": "turn-c",
        "tokenUsage": {"total": {"totalTokens": 99999, "inputTokens": 99999},
            "last": {"totalTokens": last, "inputTokens": last, "outputTokens": 0},
            "modelContextWindow": 190000}}})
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
    let notification = format!(
        "{{\"method\":\"item/agentMessage/delta\",\"params\":{{\"delta\":\"{delta}\"}}}}"
    );
    let (head, tail) = notification.split_at(2_000);
    let input =
        b"\x1b[?9001h\x1b[?1004h\x1b[m\x1b]0;C:\\bin\\codex.exe\x07\x1b[?25h\r\n".to_vec();
    let mut first = input;
    let mut second =
        b"\x1b[5;1H{\"id\":2,\"result\":{\"thread\":{\"id\":\"codex-thread-42\"}}}\r\n"
            .to_vec();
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
fn a_usage_limit_error_becomes_a_limit_with_the_reset_it_names() {
    let message = json!({
        "method": "error",
        "params": {
            "error": {
                "message": "You've hit your usage limit.",
                "codexErrorInfo": "usageLimitExceeded",
                "resetsAt": 1_790_000_000
            },
            "willRetry": false
        }
    });
    let event = decoded(&message, None).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    assert_eq!(event.text.as_deref(), Some("You've hit your usage limit."));
    let limit = event.limit.unwrap();
    assert_eq!(limit.resets_at, Some(1_790_000_000));
    assert_eq!(limit.kind, Some(LimitKind::UsageQuota));
    assert_eq!(limit.continuable, Some(true));
}

#[test]
fn a_rate_limit_error_is_a_rate_limit_that_another_account_meets_differently() {
    let message = json!({
        "method": "error",
        "params": { "error": {
            "message": "too many requests, try again in 90 seconds",
            "codexErrorInfo": "rate_limit_exceeded"
        } }
    });
    let limit = decoded(&message, None).unwrap().limit.unwrap();
    assert_eq!(limit.kind, Some(LimitKind::RateLimit));
    assert!(limit.can_continue());
}

#[test]
fn a_failed_turn_with_a_usage_limit_uses_the_exhausted_window_for_the_reset() {
    let snapshot = json!({
        "method": "account/rateLimits/updated",
        "params": { "rateLimits": {
            "primary": { "usedPercent": 100.0, "windowDurationMins": 300, "resetsAt": 1_790_000_000 },
            "secondary": { "usedPercent": 40.0, "windowDurationMins": 10_080, "resetsAt": 1_790_500_000 }
        } }
    });
    let hint = exhausted_window(&read_message(&snapshot)).unwrap();
    assert_eq!(hint.bucket.as_deref(), Some("codex:five_hour"));

    let failed = json!({
        "method": "turn/completed",
        "params": { "turn": { "status": "failed", "error": {
            "message": "usage limit",
            "codexErrorInfo": "usage_limit_exceeded"
        } } }
    });
    let event = decoded(&failed, Some(&hint)).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    let limit = event.limit.unwrap();
    assert_eq!(limit.resets_at, Some(1_790_000_000));
    assert_eq!(limit.bucket.as_deref(), Some("codex:five_hour"));
    assert_eq!(
        decoded(&failed, None).unwrap().limit.unwrap().resets_at,
        None
    );
}

#[test]
fn every_rate_limit_snapshot_reports_its_windows_as_quota() {
    let snapshot = json!({
        "method": "account/rateLimits/updated",
        "params": { "rateLimits": {
            "primary": { "usedPercent": 42.5, "windowDurationMins": 300, "resetsAt": 1_790_000_000 },
            "secondary": { "usedPercent": 40.0, "windowDurationMins": 10_080, "resetsAt": 1_790_500_000 }
        } }
    });
    let event = decoded(&snapshot, None).unwrap();
    assert_eq!(event.kind, "account/rateLimits/updated");
    let quota = event.report.unwrap().buckets;
    assert_eq!(
        quota
            .iter()
            .map(|bucket| (
                bucket.id.as_str(),
                UsageReport::fraction_permille(bucket),
                bucket.refill.clone()
            ))
            .collect::<Vec<_>>(),
        [
            (
                "codex:five_hour",
                Some(425),
                Refill::FixedWindow {
                    length: Some(std::time::Duration::from_secs(300 * 60)),
                    resets_at: Some(1_790_000_000)
                }
            ),
            (
                "codex:weekly",
                Some(400),
                Refill::FixedWindow {
                    length: Some(std::time::Duration::from_secs(10_080 * 60)),
                    resets_at: Some(1_790_500_000)
                }
            ),
        ]
    );
    let partial = json!({
        "method": "account/rateLimits/updated",
        "params": { "rateLimits": { "primary": { "usedPercent": 99.0, "resetsAt": 1 } } }
    });
    let quota = decoded(&partial, None).unwrap().report.unwrap().buckets;
    assert_eq!(quota.len(), 1);
    assert_eq!(
        quota[0].id, "codex:primary",
        "an unnamed window keeps its position"
    );
    assert_eq!(UsageReport::fraction_permille(&quota[0]), Some(990));
    let other = json!({ "method": "turn/completed", "params": {} });
    assert!(decoded(&other, None).unwrap().report.is_none());
}

/// A loopback server that answers one request with `body` as JSON.
fn serves_once(body: &'static str) -> (String, thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line.trim_end().is_empty() {
                break;
            }
        }
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    (address, served)
}

#[test]
fn a_codex_turn_and_an_account_read_report_the_same_window_names() {
    let (endpoint, served) = serves_once(
        r#"{"plan_type":"plus","rate_limit":{"allowed":true,
                "primary_window":{"used_percent":17,"limit_window_seconds":18000,"reset_at":1790000000},
                "secondary_window":{"used_percent":42.5,"limit_window_seconds":604800,"reset_at":1790500000}},
              "additional_rate_limits":[{"limit_name":"Spark","metered_feature":"spark",
                "rate_limit":{"allowed":true,
                  "primary_window":{"used_percent":3,"limit_window_seconds":18000,"reset_at":1790000000}}}]}"#,
    );
    let home = tempfile::tempdir().unwrap();
    let login = r#"{"tokens":{"access_token":"opaque-token","account_id":"acct"}}"#;
    let credentials: coqui_acp_api::Credentials = [("auth_file", login)].into_iter().collect();
    let grant = coqui_acp_api::AccountGrant::new("team/a", "codex-chatgpt")
        .credentials(credentials)
        .state_dir(home.path().to_string_lossy());
    let options = coqui_acp_codex::account_usage::ReadOptions::new().endpoint(endpoint);
    let account = coqui_acp_codex::account_usage::read_limits(&grant, &options)
        .expect("the account is read");
    served.join().unwrap();
    let account: Vec<String> = account
        .buckets
        .into_iter()
        .map(|bucket| bucket.id)
        .collect();

    // The same windows as a turn's `account/rateLimits/updated` notifications report them: the
    // default limit names none, an additional limit names itself.
    let turn: Vec<String> = [
        json!({
            "method": "account/rateLimits/updated",
            "params": { "rateLimits": {
                "primary": { "usedPercent": 17, "windowDurationMins": 300, "resetsAt": 1_790_000_000 },
                "secondary": { "usedPercent": 42.5, "windowDurationMins": 10_080, "resetsAt": 1_790_500_000 }
            } }
        }),
        json!({
            "method": "account/rateLimits/updated",
            "params": { "rateLimits": {
                "limitId": "spark",
                "primary": { "usedPercent": 3, "windowDurationMins": 300, "resetsAt": 1_790_000_000 }
            } }
        }),
    ]
    .iter()
    .flat_map(|message| decode_quota(&read_message(message)))
    .map(|bucket| bucket.id)
    .collect();
    assert_eq!(
        account,
        ["codex:five_hour", "codex:weekly", "spark:five_hour"]
    );
    assert_eq!(turn, account);
}

#[test]
fn a_usage_snapshot_below_the_limit_and_other_errors_are_not_limits() {
    let below = json!({
        "method": "account/rateLimits/updated",
        "params": { "rateLimits": { "primary": { "usedPercent": 99.0, "resetsAt": 1 } } }
    });
    assert_eq!(exhausted_window(&read_message(&below)), None);
    let other = json!({
        "method": "error",
        "params": { "error": { "message": "boom", "codexErrorInfo": "internalServerError" } }
    });
    let event = decoded(&other, None).unwrap();
    assert_eq!(event.kind, "error");
    assert_eq!(event.limit, None);
}

fn error_with(info: &str) -> Value {
    json!({
        "method": "error",
        "params": { "error": { "message": "words of the server", "codexErrorInfo": info } }
    })
}

#[test]
fn an_unauthorized_codex_error_marks_the_account_sign_in_needed() {
    let message = json!({
        "method": "error",
        "params": { "error": {
            "message": "401 Unauthorized",
            "codexErrorInfo": "unauthorized"
        } }
    });
    let event = decoded(&message, None).unwrap();
    assert_eq!(event.kind, LIMIT_EVENT);
    let limit = event.limit.unwrap();
    assert!(ai6::needs_sign_in(&limit), "{limit:?}");
    assert_eq!(limit.text.as_deref(), Some("401 Unauthorized"));
    // The login is refused whatever kinds the account's limits are read as.
    let none = driver_event_for(&message, None, &[]);
    assert!(none.limit.as_ref().is_some_and(ai6::needs_sign_in));
}

#[test]
fn a_server_overload_fails_the_turn_and_limits_no_account() {
    for info in [
        "serverOverloaded",
        "flexUnavailable",
        "policyCapacityUnavailable",
    ] {
        let event = decoded(&error_with(info), None).unwrap();
        assert_eq!(event.kind, "failed", "{info}");
        assert_eq!(event.text.as_deref(), Some("words of the server"), "{info}");
        assert_eq!(event.limit, None, "{info}");
    }
    let turn = json!({
        "method": "turn/failed",
        "params": { "error": { "message": "busy", "codexErrorInfo": "serverOverloaded" } }
    });
    let event = decoded(&turn, None).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(event.limit, None);
}

#[test]
fn an_overload_codex_will_retry_is_left_to_codex_and_only_the_last_fails_the_turn() {
    for info in [
        "serverOverloaded",
        "flexUnavailable",
        "policyCapacityUnavailable",
    ] {
        let retrying = json!({
            "method": "error",
            "params": {
                "error": { "message": "words of the server", "codexErrorInfo": info },
                "willRetry": true
            }
        });
        let event = decoded(&retrying, None).unwrap();
        assert_eq!(event.kind, "error", "{info}: Codex retries it itself");
        assert_eq!(event.limit, None, "{info}");
        let last = json!({
            "method": "error",
            "params": {
                "error": { "message": "words of the server", "codexErrorInfo": info },
                "willRetry": false
            }
        });
        let event = decoded(&last, None).unwrap();
        assert_eq!(event.kind, "failed", "{info}");
        assert_eq!(event.text.as_deref(), Some("words of the server"), "{info}");
    }
}

#[test]
fn only_the_kinds_the_setting_lists_limit_the_account() {
    let usage = error_with("usageLimitExceeded");
    let rate = error_with("rateLimitExceeded");
    let only_usage = [CodexLimitKind::UsageQuota];
    assert!(driver_event_for(&usage, None, &only_usage).limit.is_some());
    let unlisted = driver_event_for(&rate, None, &only_usage);
    assert_eq!(unlisted.limit, None, "a rate limit is no limit here");
    assert_eq!(unlisted.cap_refusal, None, "and fails nothing either");
    assert!(
        driver_event_for(&rate, None, &limits::default_kinds())
            .limit
            .is_some()
    );
}

#[test]
fn a_token_cap_refusal_that_will_retry_fails_the_turn_with_the_gateways_words() {
    let words = "400 Request rejected: Current cap is 300000 tokens";
    let capped = json!({
        "method": "error",
        "params": {
            "error": { "message": words, "codexErrorInfo": "badRequest" },
            "willRetry": true
        }
    });
    let event = decoded(&capped, None).unwrap();
    assert_eq!(event.kind, "failed");
    assert_eq!(event.text.as_deref(), Some(words));
    let transient = json!({
        "method": "error",
        "params": {
            "error": { "message": "stream disconnected", "codexErrorInfo": "other" },
            "willRetry": true
        }
    });
    assert_eq!(decoded(&transient, None).unwrap().kind, "error");
}

#[test]
fn turn_completed_fixture_maps_to_completed() {
    let event = decoded(&json!({ "method": "turn/completed", "params": {} }), None).unwrap();
    assert_eq!(event.kind, "completed");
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

/// `mcp_servers.<name>.url` and `bearer_token_env_var` are Codex's streamable HTTP server
/// keys, and `sandbox`, `approvalPolicy` and `config` are `thread/start` and
/// `thread/resume` parameters, as the app-server schema this handler already speaks has
/// them.
#[test]
fn an_assistant_thread_has_only_its_mcp_servers_read_only_on_start_and_resume() {
    let terminal = ProcessTerminal::new();
    let run_id = RunId::try_new("codex-assistant-thread").unwrap();
    let environment = BTreeMap::from([
        ("CODEX_FIXTURE_THREAD_ID".to_owned(), run_id.to_string()),
        ("CODEX_FIXTURE_SHOW_POLICY".to_owned(), "1".to_owned()),
        (
            "AI6_MONEYPENNY_MCP_URL".to_owned(),
            "https://exports.example/v1/moneypenny/mcp".to_owned(),
        ),
        (
            "AI6_MONEYPENNY_MCP_TOKEN".to_owned(),
            "conversation-token".to_owned(),
        ),
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:1/mcp".to_owned(),
        ),
        ("AI6_CABLE_MCP_TOKEN".to_owned(), "cable-token".to_owned()),
        (
            "CODEX_FIXTURE_MCP_LIST".to_owned(),
            MCP_LIST_ASSISTANT.replace('\n', ""),
        ),
    ]);
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-assistant-fixture".to_owned(),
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
                mission_id: "assistant-conversation".parse().unwrap(),
                agent_id: "moneypenny".to_owned(),
                prompt: "Which Stations are busy?".to_owned(),
                initial_context: vec!["You are Moneypenny.".to_owned()],
                working_directory: cwd.clone(),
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
    let started_events = read_to_completion(&started);
    started.close().unwrap();
    let resumed = handler
        .resume(
            AgentResume {
                clearance: "desk".to_owned(),
                mission_id: "assistant-conversation".parse().unwrap(),
                run_id,
                message: Some("And now?".to_owned()),
                working_directory: cwd.clone(),
                environment,
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: true,
                project_mcp: true,
                answer_only: false,
                assistant: Some(AssistantMode::moneypenny()),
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
    resumed.close().unwrap();
    for events in [started_events, resumed_events] {
        let policy = events
            .iter()
            .find_map(|event| event.text.as_deref()?.strip_prefix("policy: "))
            .expect("the thread's policy was reported");
        let policy: Value = serde_json::from_str(policy).unwrap();
        assert_eq!(policy["sandbox"], "read-only");
        assert_eq!(policy["approvalPolicy"], "never");
        assert_eq!(policy["config"]["web_search"], "disabled");
    }
    let all_specs = terminal.specs.lock().unwrap();
    let specs = all_specs
        .iter()
        .filter(|spec| spec.argv[1] == "app-server")
        .collect::<Vec<_>>();
    assert_eq!(specs.len(), 2);
    let settings = [
        vec![
            "-c".to_owned(),
            "mcp_servers={moneypenny={url=\"https://exports.example/v1/moneypenny/mcp\",\
                 bearer_token_env_var=\"AI6_MONEYPENNY_MCP_TOKEN\",\
                 default_tools_approval_mode=\"approve\"}}"
                .to_owned(),
        ],
        no_built_in_tools(false),
        vec!["-c".to_owned(), "project_doc_max_bytes=0".to_owned()],
        untrusted_project(&cwd).to_vec(),
    ]
    .concat();
    // The fixture's feature list enables code_mode_host, secret_auth_storage and
    // tool_suggest; the kept one stays on. Codex lists the user's node_repl beside the
    // thread's own server.
    let features_off = [
        "-c",
        "features.code_mode_host=false",
        "-c",
        "features.tool_suggest=false",
    ]
    .map(str::to_owned);
    let switched_off = [
        features_off.to_vec(),
        vec![
            "-c".to_owned(),
            "mcp_servers.node_repl.enabled=false".to_owned(),
        ],
    ]
    .concat();
    let listed = all_specs
        .iter()
        .find(|spec| spec.argv[1] == "mcp")
        .expect("the MCP servers were listed");
    assert_eq!(
        listed.argv[1..],
        [
            vec!["mcp".to_owned(), "list".to_owned(), "--json".to_owned()],
            settings.clone(),
            features_off.to_vec()
        ]
        .concat(),
        "with the thread's settings and features"
    );
    let expected = [
        vec![
            "codex-assistant-fixture".to_owned(),
            "app-server".to_owned(),
        ],
        settings.clone(),
        switched_off.to_vec(),
    ]
    .concat();
    let checked = all_specs
        .iter()
        .find(|spec| spec.argv.len() > 2 && spec.argv[1..3] == ["debug", "prompt-input"])
        .expect("the tools were checked");
    assert_eq!(
        checked.argv[3..],
        [settings, switched_off.to_vec()].concat(),
        "with the app server's own settings"
    );
    assert_eq!(checked.env, specs[0].env, "and environment");
    assert_eq!(checked.cwd, specs[0].cwd, "and working directory");
    assert_no_built_in_tools(&specs[0].argv);
    assert_no_built_in_tools(&specs[1].argv);
    assert_eq!(
        specs[0].argv, expected,
        "only Moneypenny's server, no Cables"
    );
    assert_eq!(specs[1].argv, expected, "and so on resume");
    let (key, value) = expected[3].split_once('=').unwrap();
    let parsed: toml::Table = toml::from_str(&format!("{key} = {value}")).unwrap();
    let servers = parsed["mcp_servers"].as_table().unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(
        servers["moneypenny"]["bearer_token_env_var"].as_str(),
        Some("AI6_MONEYPENNY_MCP_TOKEN")
    );
    assert!(all_specs.iter().all(|spec| {
        spec.argv
            .iter()
            .all(|argument| !argument.contains("conversation-token"))
    }));
}

/// `codex debug prompt-input` of Codex 0.164.0 for an assistant with scripts.
const SCRIPTS_PROMPT: &str =
    include_str!("../tests/fixtures/codex-0.164.0/prompt-input-scripts.json");

/// An assistant Run's environment and start request, with `mode`.
fn assistant_start(mode: AssistantMode, prompt: &str) -> AgentStart {
    let environment = BTreeMap::from([
        (
            "CODEX_FIXTURE_THREAD_ID".to_owned(),
            "codex-scripts-thread".to_owned(),
        ),
        ("CODEX_FIXTURE_SHOW_POLICY".to_owned(), "1".to_owned()),
        (
            "CODEX_FIXTURE_PROMPT_INPUT".to_owned(),
            SCRIPTS_PROMPT.replace('\n', ""),
        ),
        (
            "AI6_MONEYPENNY_MCP_URL".to_owned(),
            "https://exports.example/v1/moneypenny/mcp".to_owned(),
        ),
        (
            "AI6_MONEYPENNY_MCP_TOKEN".to_owned(),
            "conversation-token".to_owned(),
        ),
    ]);
    AgentStart {
        mission_id: "assistant--scripts".parse().unwrap(),
        agent_id: "moneypenny".to_owned(),
        prompt: prompt.to_owned(),
        initial_context: vec!["You are Moneypenny.".to_owned()],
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
        assistant: Some(mode),
        overlays: Default::default(),
        loadout: Default::default(),
        web: Default::default(),
        ledger: None,
        cache_lifetime: Default::default(),
    }
}

fn reported_policy(events: &[AgentEvent]) -> Value {
    let policy = events
        .iter()
        .find_map(|event| event.text.as_deref()?.strip_prefix("policy: "))
        .expect("the thread's policy was reported");
    serde_json::from_str(policy).unwrap()
}

#[test]
fn an_assistant_with_scripts_runs_them_in_the_sandbox_profile_as_a_weakening() {
    let context =
        std::env::temp_dir().join(format!("ai6-codex-context-{}.md", std::process::id()));
    std::fs::write(&context, "CONTEXT-FILE-MARKER: her memory\n").unwrap();
    let mut mode = AssistantMode::moneypenny();
    mode.network.policy = ai6::NetworkPolicy::Limited;
    mode.interpreters.push("python3".to_owned());
    mode.files = vec!["personal".to_owned(), "scratch".to_owned()];
    mode.context_file = Some(context.to_string_lossy().into_owned());
    mode.network.allowed_hosts.push("example.com".to_owned());
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-scripts-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let terminal = ProcessTerminal::new();
    let start = assistant_start(mode.clone(), "Chart it.");
    let run = handler
        .start(start.clone(), terminal.clone().into_object())
        .unwrap();
    let events = read_to_completion(&run);
    run.close().unwrap();
    let _ = std::fs::remove_file(&context);
    assert_eq!(events[0].kind, "weakened", "{events:?}");
    let weakening = events[0].text.clone().unwrap();
    assert!(
        weakening.contains("functions.exec and functions.wait")
            && weakening.contains("inside Codex's sandbox, not only python3"),
        "{weakening}"
    );
    let policy = reported_policy(&events);
    assert_eq!(
        policy["sandbox"],
        Value::Null,
        "the profile decides: {policy}"
    );
    assert_eq!(policy["approvalPolicy"], "never");
    let instructions = policy["developerInstructions"].as_str().unwrap();
    assert!(
        instructions.starts_with("You are Moneypenny.")
            && instructions.contains("CONTEXT-FILE-MARKER: her memory")
            && instructions.contains("no network access"),
        "{instructions}"
    );

    let specs = terminal.specs.lock().unwrap();
    let server = specs
        .iter()
        .find(|spec| spec.argv[1] == "app-server")
        .unwrap();
    let has = |setting: &str| server.argv.iter().any(|argument| argument == setting);
    let starts = |prefix: &str| {
        server
            .argv
            .iter()
            .any(|argument| argument.starts_with(prefix))
    };
    assert!(
        starts("permissions.ai6_assistant={filesystem={")
            && has("default_permissions=\"ai6_assistant\"")
            && starts("shell_environment_policy.include_only=[")
            && has("project_doc_max_bytes=0"),
        "{:?}",
        server.argv
    );
    assert_eq!(has("windows.sandbox=\"mxc\""), cfg!(windows));
    assert!(
        !has("features.shell_tool=false") && !has("features.code_mode_host=false"),
        "exec and its command tools stay on: {:?}",
        server.argv
    );
    assert!(has("features.tool_suggest=false"), "other features go");
    let checked = specs
        .iter()
        .find(|spec| spec.argv.len() > 2 && spec.argv[1..3] == ["debug", "prompt-input"])
        .unwrap();
    assert!(
        !checked
            .argv
            .iter()
            .any(|a| a == "features.shell_tool=false")
    );
    drop(specs);

    let resumed = handler
        .resume(
            AgentResume {
                clearance: "desk".to_owned(),
                mission_id: start.mission_id.clone(),
                run_id: RunId::try_new("codex-scripts-thread").unwrap(),
                message: Some("Again.".to_owned()),
                working_directory: start.working_directory.clone(),
                environment: start.environment.clone(),
                model: start.model.clone(),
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
    let events = read_to_completion(&resumed);
    resumed.close().unwrap();
    let policy = reported_policy(&events);
    assert_eq!(policy["sandbox"], Value::Null);
    assert_eq!(policy["approvalPolicy"], "never");
}

#[test]
fn a_users_codex_configuration_that_widens_the_scripts_sandbox_refuses_the_thread() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-widened-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let mut mode = AssistantMode::moneypenny();
    mode.interpreters.push("python3".to_owned());
    mode.files = vec!["personal".to_owned()];
    for user in [
        json!({"permissions": {"ai6_assistant": {"network": {"enabled": true}}}}),
        json!({"shell_environment_policy": {"set": {"TMPDIR": "/elsewhere"}}}),
    ] {
        let mut start = assistant_start(mode.clone(), "Chart it.");
        start
            .environment
            .insert("CODEX_FIXTURE_USER_CONFIG".to_owned(), user.to_string());
        let terminal = ProcessTerminal::new();
        let refused = handler
            .start(start.clone(), terminal.clone().into_object())
            .err()
            .unwrap_or_else(|| panic!("started with {user}"));
        assert!(
            refused.to_string().contains("changes the sandbox"),
            "{refused}"
        );
        let refused = handler
            .resume(
                AgentResume {
                    clearance: "desk".to_owned(),
                    mission_id: start.mission_id.clone(),
                    run_id: RunId::try_new("codex-scripts-thread").unwrap(),
                    message: None,
                    working_directory: start.working_directory.clone(),
                    environment: start.environment.clone(),
                    model: start.model.clone(),
                    effort: None,
                    max_cost_micro_usd: None,
                    project_settings: false,
                    project_mcp: false,
                    answer_only: false,
                    assistant: Some(mode.clone()),
                    initial_context: Vec::new(),
                    overlays: Default::default(),
                    loadout: Default::default(),
                    web: Default::default(),
                    cache_lifetime: Default::default(),
                },
                terminal.into_object(),
            )
            .err()
            .unwrap_or_else(|| panic!("resumed with {user}"));
        assert!(
            refused.to_string().contains("changes the sandbox"),
            "{refused}"
        );
    }
}

#[test]
fn scripted_commands_run_and_are_reported_as_a_tool() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-commands-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    for unsandboxed in [false, true] {
        let mut mode = AssistantMode::moneypenny();
        mode.interpreters.push("python3".to_owned());
        mode.files = vec!["personal".to_owned()];
        mode.unsandboxed = unsandboxed;
        let terminal = ProcessTerminal::new();
        let run = handler
            .start(
                assistant_start(mode, "item: commandExecution"),
                terminal.clone().into_object(),
            )
            .unwrap();
        let events = until_end(&run);
        run.close().unwrap();
        assert_eq!(events.last().unwrap().kind, "completed", "{events:?}");
        let reported = events
            .iter()
            .any(|event| event.tools.iter().any(|tool| tool == "exec_command"));
        assert!(reported, "a script may read her files: {events:?}");
        let policy = reported_policy(&events);
        let specs = terminal.specs.lock().unwrap();
        let server = specs
            .iter()
            .find(|spec| spec.argv[1] == "app-server")
            .unwrap();
        let profiled = server
            .argv
            .iter()
            .any(|argument| argument.starts_with("permissions."));
        if unsandboxed {
            assert_eq!(policy["sandbox"], "danger-full-access");
            assert!(!profiled);
        } else {
            assert_eq!(policy["sandbox"], Value::Null);
            assert!(profiled);
        }
    }
}

fn answer_only_start(environment: BTreeMap<String, String>) -> AgentStart {
    let mut environment = environment;
    environment.insert(
        "CODEX_FIXTURE_THREAD_ID".to_owned(),
        "codex-review-thread".to_owned(),
    );
    // A thread's login is copied from `CODEX_HOME` (else `HOME`'s `.codex`): never the real one.
    let throwaway = home::tests::state_root().join("home");
    environment
        .entry("HOME".to_owned())
        .or_insert_with(|| throwaway.to_string_lossy().into_owned());
    environment
        .entry("CODEX_HOME".to_owned())
        .or_insert_with(|| throwaway.join(".codex").to_string_lossy().into_owned());
    AgentStart {
        mission_id: "review--brief".parse().unwrap(),
        agent_id: "m".to_owned(),
        prompt: "Review this.".to_owned(),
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
        answer_only: true,
        assistant: None,
        overlays: Default::default(),
        loadout: Default::default(),
        web: Default::default(),
        ledger: None,
        cache_lifetime: Default::default(),
    }
}

/// Codex 0.164.0's own answer with the settings this handler passed before the tool check.
const OFFERS_EXEC: &str =
    include_str!("../tests/fixtures/codex-0.164.0/prompt-input-main.json");
/// Codex 0.164.0's answer with the settings it passes now: the model's catalog entry still
/// brings `functions.exec` and `functions.wait`.
const ANSWER_ONLY_PROMPT: &str =
    include_str!("../tests/fixtures/codex-0.164.0/prompt-input-answer-only.json");
/// `codex mcp list --json` of Codex 0.164.0 for a user with one stdio server, `node_repl`,
/// alone and beside an assistant's `moneypenny`.
const MCP_LIST: &str = include_str!("../tests/fixtures/codex-0.164.0/mcp-list.json");
const MCP_LIST_ASSISTANT: &str =
    include_str!("../tests/fixtures/codex-0.164.0/mcp-list-assistant.json");

#[test]
fn an_answer_only_thread_codex_still_gives_exec_and_wait_is_not_started() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-catalog-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([
        (
            "CODEX_FIXTURE_PROMPT_INPUT".to_owned(),
            ANSWER_ONLY_PROMPT.replace('\n', ""),
        ),
        (
            "CODEX_FIXTURE_FEATURES".to_owned(),
            include_str!("../tests/fixtures/codex-0.164.0/features-list.txt").to_owned(),
        ),
        (
            "CODEX_FIXTURE_MCP_LIST".to_owned(),
            MCP_LIST.replace('\n', ""),
        ),
    ]);
    let refused = match handler.start(
        answer_only_start(environment),
        terminal.clone().into_object(),
    ) {
        Ok(_) => panic!("a thread offered functions.exec and functions.wait started"),
        Err(error) => error.to_string(),
    };
    assert!(
        refused.contains("functions.exec, functions.wait"),
        "{refused}"
    );
    let specs = terminal.specs.lock().unwrap();
    assert!(specs.iter().all(|spec| spec.argv[1] != "app-server"));
    let checked = specs
        .iter()
        .find(|spec| spec.argv.len() > 2 && spec.argv[1..3] == ["debug", "prompt-input"])
        .unwrap();
    let has = |setting: &str| checked.argv.iter().any(|argument| argument == setting);
    assert!(
        has("mcp_servers.node_repl.enabled=false") && has("features.code_mode_host=false"),
        "rendered with the user's server and the features off: {:?}",
        checked.argv
    );
    assert!(
        !checked
            .argv
            .iter()
            .any(|argument| argument.starts_with("features.incremental_tools")),
        "kept on, or prompt-input renders no tool"
    );
}

#[test]
fn the_users_mcp_servers_are_switched_off_on_the_app_server() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-user-servers-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([(
        "CODEX_FIXTURE_MCP_LIST".to_owned(),
        MCP_LIST.replace('\n', ""),
    )]);
    let run = handler
        .start(
            answer_only_start(environment),
            terminal.clone().into_object(),
        )
        .unwrap();
    run.close().unwrap();
    let specs = terminal.specs.lock().unwrap();
    let server = specs
        .iter()
        .find(|spec| spec.argv[1] == "app-server")
        .unwrap();
    assert!(
        server
            .argv
            .windows(2)
            .any(|pair| pair == ["-c", "mcp_servers.node_repl.enabled=false"]),
        "{:?}",
        server.argv
    );
}

#[test]
fn an_mcp_list_it_cannot_read_refuses_unless_warned() {
    for (index, output, found) in [
        (
            0,
            "Error: failed to load bootstrap configuration",
            "none of the user's is switched off",
        ),
        (
            1,
            "[{\"name\":\"we.ird\",\"enabled\":true}]",
            "\"we.ird\" of Codex's configuration cannot be switched off",
        ),
    ] {
        // An executable of its own, so the warned start reads its own list.
        let handler = CodexHandler::try_from(CodexConfig {
            executable: format!("codex-mcp-unread-fixture-{index}"),
            ..CodexConfig::default()
        })
        .unwrap();
        let mut environment =
            BTreeMap::from([("CODEX_FIXTURE_MCP_LIST".to_owned(), output.to_owned())]);
        let terminal = ProcessTerminal::new();
        let refused = match handler.start(
            answer_only_start(environment.clone()),
            terminal.clone().into_object(),
        ) {
            Ok(_) => panic!("{output}: started"),
            Err(error) => error.to_string(),
        };
        assert!(refused.contains(found), "{refused}");
        assert!(
            terminal
                .specs
                .lock()
                .unwrap()
                .iter()
                .all(|spec| spec.argv[1] != "app-server" && spec.argv[1] != "debug"),
            "refused before anything else ran"
        );
        environment.insert(TOOL_CHECK_ENV.to_owned(), "warn".to_owned());
        let run = handler
            .start(
                answer_only_start(environment),
                ProcessTerminal::new().into_object(),
            )
            .unwrap();
        let first = run.next_event(1_000).unwrap().unwrap();
        assert_eq!(first.kind, "weakened");
        let text = first.text.unwrap();
        assert!(text.contains(found), "{text}");
        run.close().unwrap();
    }
}

#[test]
fn an_answer_only_thread_offered_extra_tools_is_not_started() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-strict-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([(
        "CODEX_FIXTURE_PROMPT_INPUT".to_owned(),
        OFFERS_EXEC.replace('\n', ""),
    )]);
    let refused = match handler.start(
        answer_only_start(environment),
        terminal.clone().into_object(),
    ) {
        Ok(_) => panic!("a thread offered functions.exec started"),
        Err(error) => error.to_string(),
    };
    assert!(refused.contains("functions.exec"), "{refused}");
    let specs = terminal.specs.lock().unwrap();
    assert!(
        specs.iter().all(|spec| spec.argv[1] != "app-server"),
        "no app server was started"
    );
    let checked = specs
        .iter()
        .find(|spec| spec.argv.len() > 2 && spec.argv[1..3] == ["debug", "prompt-input"])
        .unwrap();
    assert!(
        checked
            .argv
            .ends_with(&["-c".to_owned(), "model=\"gpt-6.1-sol\"".to_owned()]),
        "what Codex offers depends on the model: {:?}",
        checked.argv
    );
}

#[test]
fn a_warned_thread_starts_and_reports_the_extra_tools_first() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-warn-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let environment = BTreeMap::from([
        (
            "CODEX_FIXTURE_PROMPT_INPUT".to_owned(),
            OFFERS_EXEC.replace('\n', ""),
        ),
        (TOOL_CHECK_ENV.to_owned(), "warn".to_owned()),
    ]);
    let run = handler
        .start(
            answer_only_start(environment),
            ProcessTerminal::new().into_object(),
        )
        .unwrap();
    let first = run.next_event(1_000).unwrap().unwrap();
    assert_eq!(first.kind, "weakened");
    let text = first.text.unwrap();
    assert!(
        text.contains("functions.exec") && text.contains("mcp__cua_repl.js"),
        "{text}"
    );
    run.close().unwrap();
}

#[test]
fn an_answer_only_thread_with_no_tool_passes_and_keeps_its_plumbing() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-pass-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let run = handler
        .start(
            answer_only_start(BTreeMap::new()),
            terminal.clone().into_object(),
        )
        .unwrap();
    run.close().unwrap();
    let specs = terminal.specs.lock().unwrap();
    let server = specs
        .iter()
        .find(|spec| spec.argv[1] == "app-server")
        .unwrap();
    assert!(
        server
            .argv
            .iter()
            .any(|a| a == "features.code_mode_host=false")
    );
    assert!(
        !server
            .argv
            .iter()
            .any(|a| a.starts_with("features.secret_auth_storage"))
    );
}

#[test]
fn the_feature_list_is_reused_only_for_the_same_codex_home_and_the_tools_rendered_every_time() {
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-cache-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    for home in ["C:\\agents\\one", "C:\\agents\\one", "C:\\agents\\two"] {
        let environment = BTreeMap::from([("CODEX_HOME".to_owned(), home.to_owned())]);
        // A `desk` thread: an answer-only one runs with a home of its own, whatever the
        // configured one is.
        let mut start = answer_only_start(environment);
        start.answer_only = false;
        let run = handler
            .start(start, terminal.clone().into_object())
            .unwrap();
        run.close().unwrap();
    }
    let specs = terminal.specs.lock().unwrap();
    let count = |command: &str| {
        specs
            .iter()
            .filter(|spec| spec.argv.get(1).map(String::as_str) == Some(command))
            .count()
    };
    assert_eq!(count("--version"), 3, "the version is asked every time");
    assert_eq!(
        count("features"),
        2,
        "another CODEX_HOME is another configuration"
    );
    assert_eq!(
        count("mcp"),
        2,
        "the MCP servers are reused with the features"
    );
    assert_eq!(
        count("debug"),
        3,
        "what Codex offers is rendered on every start"
    );
    assert_eq!(count("app-server"), 3);
}

#[test]
fn an_answer_only_thread_carries_no_home_instructions() {
    let mission = "answer-only-home-instructions";
    let base =
        std::env::temp_dir().join(format!("ai6-codex-answer-only-{}", std::process::id()));
    let configured = base.join("configured");
    std::fs::create_dir_all(&configured).unwrap();
    std::fs::write(configured.join("AGENTS.md"), "HOME-INSTRUCTIONS").unwrap();
    std::fs::write(configured.join("AGENTS.override.md"), "HOME-OVERRIDE").unwrap();
    std::fs::write(configured.join("config.toml"), "model = \"home\"").unwrap();
    std::fs::write(configured.join("auth.json"), "{\"login\":true}").unwrap();
    let configured_text = configured.to_string_lossy().into_owned();
    let environment = BTreeMap::from([("CODEX_HOME".to_owned(), configured_text.clone())]);
    let terminal = ProcessTerminal::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-cache-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let mut start = answer_only_start(environment);
    start.mission_id = mission.parse().unwrap();
    let run = handler
        .start(start, terminal.clone().into_object())
        .unwrap();
    let (server_home, copied) = {
        let specs = terminal.specs.lock().unwrap();
        assert!(!specs.is_empty());
        // The tool check's commands and the app server alike read the home Codex runs with.
        for spec in specs.iter() {
            let env = spec.env.as_ref().expect("the whole environment is given");
            let home = env.get("CODEX_HOME").expect("CODEX_HOME is set");
            assert_ne!(home, &configured_text, "{:?}", spec.argv);
            for name in ["AGENTS.md", "AGENTS.override.md", "config.toml"] {
                assert!(
                    !Path::new(home).join(name).exists(),
                    "{name} in the home of {:?}",
                    spec.argv
                );
            }
        }
        let server = specs
            .iter()
            .find(|spec| spec.argv[1] == "app-server")
            .unwrap();
        assert!(
            server
                .argv
                .windows(2)
                .any(|pair| pair == ["-c", "cli_auth_credentials_store=\"file\""]),
            "{:?}",
            server.argv
        );
        let home = server.env.as_ref().unwrap()["CODEX_HOME"].clone();
        let copied = std::fs::read_to_string(Path::new(&home).join("auth.json")).unwrap();
        (home, copied)
    };
    assert_eq!(
        copied, "{\"login\":true}",
        "the account's login, and only it, is in the home"
    );
    run.close().unwrap();
    assert!(
        !Path::new(&server_home).join("auth.json").exists(),
        "the login copy goes when the Run closes"
    );
    assert_eq!(
        std::fs::read_to_string(configured.join("AGENTS.md")).unwrap(),
        "HOME-INSTRUCTIONS",
        "the configured home is left as it was"
    );
    let _ = std::fs::remove_dir_all(&server_home);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_feature_list_with_lines_it_cannot_read_refuses_unless_warned() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-unread-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let features = "code_mode_host stable true\nWARNING: the plugin cache is stale";
    let mut environment =
        BTreeMap::from([("CODEX_FIXTURE_FEATURES".to_owned(), features.to_owned())]);
    let refused = match handler.start(
        answer_only_start(environment.clone()),
        ProcessTerminal::new().into_object(),
    ) {
        Ok(_) => panic!("a feature list with a line it cannot read was accepted"),
        Err(error) => error.to_string(),
    };
    assert!(refused.contains("plugin cache is stale"), "{refused}");
    environment.insert(TOOL_CHECK_ENV.to_owned(), "warn".to_owned());
    let run = handler
        .start(
            answer_only_start(environment),
            ProcessTerminal::new().into_object(),
        )
        .unwrap();
    let first = run.next_event(1_000).unwrap().unwrap();
    assert_eq!(first.kind, "weakened");
    assert!(first.text.unwrap().contains("not a feature"));
    run.close().unwrap();
}

/// Events until the Run ends (`completed` or `failed`), at most a minute.
fn until_end(run: &Object<dyn AgentSession>) -> Vec<AgentEvent> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut events = Vec::new();
    while Instant::now() < deadline {
        match run.next_event(200) {
            Ok(Some(event)) => {
                let end = matches!(event.kind.as_str(), "completed" | "failed");
                events.push(event);
                if end {
                    break;
                }
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
    events
}

#[test]
fn a_restricted_thread_that_uses_a_tool_is_ended() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-trip-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    for item in [
        "commandExecution",
        "fileChange",
        "webSearch",
        "mcpToolCall other",
    ] {
        let mut start = answer_only_start(BTreeMap::new());
        start.prompt = format!("item: {item}");
        let run = handler
            .start(start, ProcessTerminal::new().into_object())
            .unwrap();
        let events = until_end(&run);
        let last = events.last().expect("the Run ended");
        assert_eq!(last.kind, "failed", "{item}: {events:?}");
        let reason = last.text.as_deref().unwrap_or_default();
        assert!(reason.contains("restricted Codex thread used"), "{reason}");
        assert!(
            !events
                .iter()
                .any(|event| event.text.as_deref() == Some("after")),
            "nothing after the tool use is read: {events:?}"
        );
    }
}

#[test]
fn a_restricted_thread_may_call_its_own_servers_and_talk() {
    let nothing = Restriction::default();
    assert_eq!(
        forbidden_use(
            &read_message(&json!({"method":"item/started","params":{"item":{
                "type":"mcpToolCall","server":"moneypenny","tool":"board"}}})),
            &Restriction {
                servers: vec!["moneypenny".to_owned()],
                ..Restriction::default()
            }
        ),
        None
    );
    for kind in ["agentMessage", "reasoning", "userMessage"] {
        let message = json!({"method":"item/completed","params":{"item":{"type":kind}}});
        assert_eq!(
            forbidden_use(&read_message(&message), &nothing),
            None,
            "{kind}"
        );
    }
    let unknown = json!({"method":"item/started","params":{"item":{"type":"hologram"}}});
    assert!(
        forbidden_use(&read_message(&unknown), &nothing).is_some(),
        "an unknown item is a tool"
    );
    let question = json!({"id": 4, "method": "item/tool/requestUserInput", "params": {}});
    assert!(forbidden_use(&read_message(&question), &nothing).is_some());
    let refresh = json!({"id": 5, "method": "account/chatgptAuthTokens/refresh"});
    assert_eq!(
        forbidden_use(&read_message(&refresh), &nothing),
        None,
        "plumbing is not a tool"
    );
}

#[test]
fn scripts_admit_commands_and_only_with_directories_file_changes() {
    let item = |kind: &str| json!({"method":"item/started","params":{"item":{"type":kind}}});
    let mut mode = AssistantMode::moneypenny();
    mode.interpreters.push("python3".to_owned());
    let scripts = restriction(false, Some(&mode), None, false).unwrap();
    assert_eq!(
        forbidden_use(&read_message(&item("commandExecution")), &scripts),
        None
    );
    assert!(
        forbidden_use(&read_message(&item("fileChange")), &scripts).is_some(),
        "no directory to write"
    );
    assert!(forbidden_use(&read_message(&item("webSearch")), &scripts).is_some());
    mode.files.push("personal".to_owned());
    let files = restriction(false, Some(&mode), None, false).unwrap();
    assert_eq!(
        forbidden_use(&read_message(&item("fileChange")), &files),
        None
    );
    let approval = json!({"id": 3, "method": COMMAND_APPROVAL, "params": {}});
    assert!(
        forbidden_use(&read_message(&approval), &files).is_some(),
        "a thread that never asks has nothing to approve"
    );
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
fn an_assistant_mode_the_codex_handler_cannot_confine_is_refused() {
    let environment = BTreeMap::from([
        (
            "AI6_MONEYPENNY_MCP_URL".to_owned(),
            "https://exports.example/v1/moneypenny/mcp".to_owned(),
        ),
        ("AI6_MONEYPENNY_MCP_TOKEN".to_owned(), "token".to_owned()),
    ]);
    let mut skills = AssistantMode::moneypenny();
    skills.skills.push("pdf".to_owned());
    skills.skills_dir = Some(
        std::env::temp_dir()
            .join(".claude")
            .to_string_lossy()
            .into_owned(),
    );
    let refused = assistant_argv("codex", &environment, &skills, None).unwrap_err();
    assert_eq!(refused.status, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(
        refused.to_string().contains("no list of allowed skills"),
        "{refused}"
    );
    assert!(
        assistant_argv(
            "codex",
            &BTreeMap::new(),
            &AssistantMode::moneypenny(),
            None
        )
        .is_err(),
        "no endpoint in the environment"
    );
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    assert!(
        handler.assistant_skills().unwrap().is_some(),
        "a Station installs no skill for it"
    );
}

#[test]
fn her_default_network_is_denied_and_the_handler_keeps_to_it() {
    assert_eq!(
        AssistantMode::moneypenny().network.policy,
        ai6::NetworkPolicy::Denied
    );
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    assert_eq!(handler.assistant_network().unwrap(), None);
}

#[test]
fn without_interpreters_files_and_a_network_add_no_tool_and_she_is_told() {
    let environment = BTreeMap::from([
        (
            "AI6_MONEYPENNY_MCP_URL".to_owned(),
            "https://exports.example/v1/moneypenny/mcp".to_owned(),
        ),
        ("AI6_MONEYPENNY_MCP_TOKEN".to_owned(), "token".to_owned()),
    ]);
    let mut mode = AssistantMode::moneypenny();
    mode.files.push("personal".to_owned());
    mode.network.policy = ai6::NetworkPolicy::Open;
    let argv = assistant_argv("codex", &environment, &mode, None).unwrap();
    assert_no_built_in_tools(&argv);
    assert!(
        !argv
            .iter()
            .any(|argument| argument.starts_with("permissions.")),
        "no sandbox profile without scripts: {argv:?}"
    );
    assert_eq!(
        restriction(false, Some(&mode), None, false),
        Some(Restriction {
            servers: vec!["moneypenny".to_owned()],
            commands: false,
            file_changes: false,
            asks_file_changes: false,
        })
    );
    let told = assistant_instructions(
        &mode,
        Scripts::None,
        CodexConfig::default().context_file_bytes,
    )
    .unwrap();
    assert!(
        told.iter().any(|line| line.contains("no file tools")),
        "{told:?}"
    );
    let mut params = ThreadPolicy::default();
    set_approval_policy(&mut params, &environment, true, Scripts::None, false);
    assert_eq!(params.sandbox, Some("read-only"));
}

#[test]
fn an_assistant_with_cable_grants_gets_both_servers() {
    let environment = BTreeMap::from([
        (
            "AI6_MONEYPENNY_MCP_URL".to_owned(),
            "https://exports.example/v1/moneypenny/mcp".to_owned(),
        ),
        ("AI6_MONEYPENNY_MCP_TOKEN".to_owned(), "token".to_owned()),
        (
            "AI6_ASSISTANT_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:4100/mcp".to_owned(),
        ),
        (
            "AI6_ASSISTANT_CABLE_MCP_TOKEN".to_owned(),
            "cable-token".to_owned(),
        ),
    ]);
    let argv = assistant_argv(
        "codex",
        &environment,
        &AssistantMode::moneypenny().cables(),
        None,
    )
    .unwrap();
    let (key, value) = argv[3].split_once('=').unwrap();
    let parsed: toml::Table = toml::from_str(&format!("{key} = {value}")).unwrap();
    assert_eq!(
        parsed["mcp_servers"],
        toml::Value::Table(
            toml::from_str(
                "moneypenny = { url = \"https://exports.example/v1/moneypenny/mcp\", \
                     bearer_token_env_var = \"AI6_MONEYPENNY_MCP_TOKEN\", \
                     default_tools_approval_mode = \"approve\" }\n\
                     cables = { url = \"http://127.0.0.1:4100/mcp\", \
                     bearer_token_env_var = \"AI6_ASSISTANT_CABLE_MCP_TOKEN\", \
                     default_tools_approval_mode = \"approve\" }"
            )
            .unwrap()
        )
    );
    assert!(!argv.iter().any(|a| a.contains("cable-token")));
}

#[test]
fn an_answer_only_app_server_has_no_mcp_server_at_all() {
    let argv = answer_only_argv("codex");
    assert_eq!(argv[..4], ["codex", "app-server", "-c", "mcp_servers={}"]);
    let (key, value) = argv[3].split_once('=').unwrap();
    let parsed: toml::Table = toml::from_str(&format!("{key} = {value}")).unwrap();
    assert!(parsed["mcp_servers"].as_table().unwrap().is_empty());
    assert_no_built_in_tools(&argv);
    assert!(
        argv.windows(2)
            .any(|pair| pair == ["-c", "project_doc_max_bytes=0"]),
        "the checkout's AGENTS.md is no input of an answer-only thread: {argv:?}"
    );
}

/// Asserts the `-c` overrides that leave Codex no shell, no exec, no image reading, no web
/// search, no sub-agents and no app connectors, each parsed as Codex parses a `-c` value.
fn assert_no_built_in_tools(argv: &[String]) {
    let mut settings = toml::Table::new();
    for pair in argv.windows(2).filter(|pair| pair[0] == "-c") {
        let parsed: toml::Table = toml::from_str(&pair[1]).unwrap();
        for (key, value) in parsed {
            match (settings.get_mut(&key), value) {
                (Some(toml::Value::Table(merged)), toml::Value::Table(more)) => {
                    merged.extend(more);
                }
                (_, value) => {
                    settings.insert(key, value);
                }
            }
        }
    }
    let off = |table: &str, key: &str| settings[table][key].as_bool();
    assert_eq!(off("features", "shell_tool"), Some(false), "{argv:?}");
    assert_eq!(
        settings["tools"]["experimental_request_user_input"]["enabled"].as_bool(),
        Some(false),
        "{argv:?}"
    );
    assert!(
        settings["tools"].get("view_image").is_none(),
        "Codex 0.164.0 ignores it as unrecognized: {argv:?}"
    );
    assert_eq!(off("features", "multi_agent"), Some(false), "{argv:?}");
    assert_eq!(off("agents", "enabled"), Some(false), "{argv:?}");
    assert_eq!(off("features", "apps"), Some(false), "{argv:?}");
    assert_eq!(
        settings["skills"]["max_context_tokens"].as_integer(),
        Some(1),
        "{argv:?}"
    );
    assert_eq!(
        settings["web_search"].as_str(),
        Some("disabled"),
        "{argv:?}"
    );
}

#[test]
fn cable_mcp_config_passes_url_and_token_name_without_token_value() {
    let environment = std::collections::BTreeMap::from([
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:43210/mcp".to_owned(),
        ),
        (
            "AI6_CABLE_MCP_TOKEN".to_owned(),
            "run-secret-token".to_owned(),
        ),
    ]);

    let argv = app_server_argv("codex", &environment, &RunNetwork::default());
    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.ai6-cables.url=\"http://127.0.0.1:43210/mcp\""
    }));
    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.ai6-cables.bearer_token_env_var=\"AI6_CABLE_MCP_TOKEN\""
    }));
    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.ai6-cables.default_tools_approval_mode=\"approve\""
    }));
    assert!(
        argv.iter()
            .all(|argument| !argument.contains("run-secret-token"))
    );
}

/// The `thread/tokenUsage/updated` notification as the app-server protocol's schema
/// describes it; the figures are invented.
fn token_usage_notification() -> Value {
    json!({
        "method": "thread/tokenUsage/updated",
        "params": {
            "threadId": "thread-1",
            "turnId": "turn-1",
            "tokenUsage": {
                "total": { "totalTokens": 9000, "inputTokens": 8000, "cachedInputTokens": 3000,
                           "outputTokens": 1000, "reasoningOutputTokens": 200 },
                "last": { "totalTokens": 1500, "inputTokens": 1200, "cachedInputTokens": 700,
                          "outputTokens": 300, "reasoningOutputTokens": 50 },
                "modelContextWindow": 272000
            }
        }
    })
}

#[test]
fn a_token_usage_notification_reports_the_last_request_as_an_addition() {
    let event = decoded(&token_usage_notification(), None).unwrap();
    assert_eq!(event.kind, "thread/tokenUsage/updated");
    let spend = event.report.unwrap().spend.unwrap();
    assert_eq!(
        (
            spend.input,
            spend.output,
            spend.cache_read,
            spend.cache_write
        ),
        (500, 300, 700, 0)
    );
    assert_eq!(spend.cost_micro_usd, None, "Codex reports no cost");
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

#[test]
fn other_notifications_and_a_total_without_last_carry_no_usage() {
    let delta = json!({ "method": "item/agentMessage/delta", "params": { "delta": "hi" } });
    assert!(decoded(&delta, None).unwrap().report.is_none());
    let total_only = json!({
        "method": "thread/tokenUsage/updated",
        "params": { "tokenUsage": { "total": { "totalTokens": 1 } } }
    });
    assert!(decoded(&total_only, None).unwrap().report.is_none());
}

/// Real Codex 0.164.0 listed skills of its home and of the project only: `skills.*` settings and
/// `skills/list` with extra roots added none, so the routing line is the delivery.
#[test]
fn an_overlays_skill_is_a_routing_line_in_the_developer_instructions() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-overlay-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let terminal = ProcessTerminal::new();
    let mut start = assistant_start(AssistantMode::moneypenny(), "Do it.");
    start.assistant = None;
    start.clearance = "field".to_owned();
    start.overlays.skills.push(ai6::OverlaySkill {
        name: "review".to_owned(),
        overlay: "tools".to_owned(),
        description: "Reviews a change.".to_owned(),
        path: "/store/tools/skills/review".to_owned(),
        native: true,
    });
    let run = handler.start(start, terminal.into_object()).unwrap();
    let events = read_to_completion(&run);
    let instructions = reported_policy(&events)["developerInstructions"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        instructions.starts_with("You are Moneypenny."),
        "{instructions}"
    );
    assert!(
        instructions.contains("Skill `review` (overlay `tools`)"),
        "{instructions}"
    );
    assert!(
        instructions.contains("/store/tools/skills/review/SKILL.md"),
        "{instructions}"
    );
    run.close().unwrap();
}

/// The developer instructions of a thread begin with the stable part (the same for every Run of
/// the Agent and role), then the routing lines, and end with the Run's own part: two Runs of
/// one Agent get instructions that are byte-identical up to it, so the prefix a cache keys on
/// runs on past Codex's own base prompt.
#[test]
fn the_developer_instructions_lead_with_the_stable_part_and_end_with_the_runs_own() {
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-overlay-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let skill = ai6::OverlaySkill {
        name: "review".to_owned(),
        overlay: "tools".to_owned(),
        description: "Reviews a change.".to_owned(),
        path: "/store/tools/skills/review".to_owned(),
        native: true,
    };
    let mut told = Vec::new();
    for own in ["hand-off of the first Run", "a request unlike the first's"] {
        let mut start = assistant_start(AssistantMode::moneypenny(), "Do it.");
        start.assistant = None;
        start.clearance = "field".to_owned();
        start.initial_context = vec![
            "Cable instructions".to_owned(),
            "You are 007.".to_owned(),
            own.to_owned(),
        ];
        start.overlays.skills.push(skill.clone());
        start.overlays.routing_after = Some(2);
        let run = handler
            .start(start, ProcessTerminal::new().into_object())
            .unwrap();
        let events = read_to_completion(&run);
        told.push(
            reported_policy(&events)["developerInstructions"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
        run.close().unwrap();
    }
    let routing = ai6::RunOverlays {
        skills: vec![skill],
        ..ai6::RunOverlays::default()
    }
    .routing(false)
    .unwrap();
    let lead = format!("Cable instructions\n\nYou are 007.\n\n{routing}\n\n");
    for text in &told {
        assert!(text.starts_with(&lead), "{text}");
    }
    assert!(told[0].ends_with("hand-off of the first Run"));
    assert!(told[1].ends_with("a request unlike the first's"));
    assert_eq!(told[0][..lead.len()], told[1][..lead.len()]);
}

/// Opens a Mission thread carrying its loadout MCP arguments on the fixture app server.
fn open_with_loadout(
    terminal: &ProcessTerminal,
    environment: &BTreeMap<String, String>,
    cwd: &str,
    loadout_overrides: Vec<String>,
) -> Result<CodexRun, ProviderError> {
    let config = CodexConfig {
        executable: "codex-loadout-fixture".to_owned(),
        ..CodexConfig::default()
    };
    open(Opening {
        config: &config,
        terminal: terminal.clone().into_object(),
        cwd,
        environment,
        mode: Mode {
            config: &config,
            project_settings: false,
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
        loadout_overrides,
        escalation_refused: false,
        home: None,
    })
}

#[test]
fn a_missions_loadout_mcp_server_and_tool_filter_reach_the_app_server() {
    let cwd = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let server = ai6::LoadoutMcp {
        name: "files".to_owned(),
        command: vec!["mcp-files".to_owned()],
        deny: vec!["delete".to_owned()],
        optional: false,
    };
    let loadout = ai6::RunLoadout {
        mcp_servers: vec![server],
        ..Default::default()
    };
    let applied = loadout::apply(
        &loadout,
        &BTreeMap::new(),
        &cwd,
        false,
        Duration::from_secs(30),
    )
    .unwrap();
    let environment = BTreeMap::from([
        (
            "CODEX_FIXTURE_THREAD_ID".to_owned(),
            "codex-loadout-thread".to_owned(),
        ),
        ("CODEX_FIXTURE_SHOW_POLICY".to_owned(), "1".to_owned()),
    ]);
    let terminal = ProcessTerminal::new();
    let run = open_with_loadout(&terminal, &environment, &cwd, applied).unwrap();
    run.send_message(AgentMessage {
        text: "go".to_owned(),
    })
    .unwrap();
    let events = read_to_completion(&run.into_object());
    assert!(events.iter().any(|event| event.kind == "completed"));
    let specs = terminal.specs.lock().unwrap();
    let argv = &specs
        .iter()
        .find(|spec| spec.argv[1] == "app-server")
        .unwrap()
        .argv;
    let has = |setting: &str| argv.iter().any(|argument| argument == setting);
    assert!(has("mcp_servers.files.command=\"mcp-files\""), "{argv:?}");
    assert!(
        has("mcp_servers.files.disabled_tools=[\"delete\"]"),
        "{argv:?}"
    );
    assert!(
        !argv
            .iter()
            .any(|a| a.starts_with("shell_environment_policy")),
        "a Mission's commands keep their environment: {argv:?}"
    );
}

#[test]
fn a_codex_start_whose_granted_server_fails_ends_naming_it() {
    let cwd = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let files = |optional| ai6::LoadoutMcp {
        name: "files".to_owned(),
        command: vec!["mcp-files".to_owned()],
        deny: Vec::new(),
        optional,
    };
    let environment = BTreeMap::from([
        ("CODEX_FIXTURE_THREAD_ID".to_owned(), "t-1".to_owned()),
        ("CODEX_FIXTURE_FAIL_SERVER".to_owned(), "files".to_owned()),
    ]);
    let start = |optional| {
        let loadout = ai6::RunLoadout {
            mcp_servers: vec![files(optional)],
            ..Default::default()
        };
        let applied = loadout::apply(
            &loadout,
            &BTreeMap::new(),
            &cwd,
            false,
            Duration::from_secs(5),
        )
        .unwrap();
        assert!(
            applied.iter().any(|argument| argument.starts_with("mcp_servers.files.startup_timeout_sec=5")),
            "{applied:?}"
        );
        open_with_loadout(&ProcessTerminal::new(), &environment, &cwd, applied)
    };
    let failed = start(false)
        .err()
        .expect("the start went on without its server");
    let text = failed.to_string();
    assert!(text.contains(ai6::SERVER_MISSING), "{text}");
    assert!(text.contains("files"), "{text}");
    // An optional server is not required: the start goes on.
    assert!(start(true).is_ok());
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
