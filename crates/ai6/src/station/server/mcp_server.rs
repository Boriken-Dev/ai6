//! A stdio MCP server the Station starts itself and stops again: to list its tools, or to see
//! that it answers before a Run whose handler cannot say which servers attached.
//!
//! `[harness] mcp_tools_timeout` bounds the talk with one server and `mcp_tools_bytes` each line
//! it sends; each refusal names its setting.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use coqui_acp_api::jsonrpc::{Message, Request, Response, RpcId};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{DaemonState, credentials, loadout_run};
use crate::AgentEvent;
use crate::bounds::{Limit, TimeLimit};
use crate::directorates::section_00::loadout::{RunLoadout, SERVER_OPTIONAL_MISSING};
use crate::directorates::section_00::programs;
use crate::mcp_client::{InitializeParams, InitializeResult, Pong};

/// The protocol version this Station asks for; a server answers with the one it speaks.
const PROTOCOL_VERSION: &str = "2025-06-18";

/// A started server, stopped when this is dropped.
pub(super) struct Server {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Result<String, String>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_reader: Option<std::thread::JoinHandle<()>>,
    deadline: Option<Instant>,
    timeout: TimeLimit,
    next_id: i64,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// Starts `command` with `environment` and nothing else, in `directory` when one is given.
    pub(super) fn start(
        command: &[String],
        environment: &BTreeMap<String, String>,
        directory: Option<&Path>,
        timeout: TimeLimit,
        bytes: Limit,
    ) -> Result<Self, String> {
        let (program, arguments) = command
            .split_first()
            .ok_or("the server has no command to start")?;
        // Looked for on the environment's PATH by its PATHEXT, which finds a Windows `.cmd`.
        let found = programs::find_program(program, environment);
        let mut spawned = Command::new(found.as_deref().unwrap_or(Path::new(program)));
        spawned
            .args(arguments)
            .env_clear()
            .envs(environment)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(directory) = directory {
            spawned.current_dir(directory);
        }
        let mut child = spawned
            .spawn()
            .map_err(|error| format!("{program} could not be started: {error}"))?;
        let stdin = child.stdin.take();
        let (lines, received) = mpsc::channel();
        if let Some(stdout) = child.stdout.take() {
            std::thread::Builder::new()
                .name("ai6-mcp-server".to_owned())
                .spawn(move || read_lines(stdout, bytes, &lines))
                .map_err(|error| error.to_string())?;
        }
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let mut stderr_reader = None;
        if let Some(mut output) = child.stderr.take() {
            let kept = stderr.clone();
            stderr_reader = std::thread::Builder::new()
                .name("ai6-mcp-server-err".to_owned())
                .spawn(move || {
                    let mut chunk = [0_u8; 1024];
                    while let Ok(read) = output.read(&mut chunk) {
                        if read == 0 {
                            return;
                        }
                        if let Ok(mut kept) = kept.lock() {
                            kept.extend_from_slice(&chunk[..read]);
                            let over = kept.len().saturating_sub(4096);
                            kept.drain(..over);
                        }
                    }
                })
                .map(Some)
                .map_err(|error| error.to_string())?;
        }
        Ok(Self {
            child,
            stdin,
            lines: received,
            stderr,
            stderr_reader,
            deadline: timeout.get().map(|limit| Instant::now() + limit),
            timeout,
            next_id: 0,
        })
    }

    /// `reason`, with the tail of what the server wrote to its error output, which is often the
    /// reason itself.
    fn because(&mut self, reason: String) -> String {
        // A server that has stopped has said all it will; wait for the reader to have it, but not
        // on a process it left behind that holds the pipe.
        if self.child.try_wait().ok().flatten().is_some()
            && let Some(reader) = self.stderr_reader.take()
        {
            let until = Instant::now() + Duration::from_secs(1);
            while !reader.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            if reader.is_finished() {
                let _ = reader.join();
            }
        }
        let said = self
            .stderr
            .lock()
            .map(|kept| String::from_utf8_lossy(&kept).trim().to_owned())
            .unwrap_or_default();
        if said.is_empty() {
            reason
        } else {
            format!("{reason}; its error output ended: {said}")
        }
    }

    pub(super) fn send<M: Serialize>(&mut self, message: &M) -> Result<(), String> {
        let mut line = serde_json::to_string(message).map_err(|error| error.to_string())?;
        line.push('\n');
        let stdin = self.stdin.as_mut().ok_or("the server's input is closed")?;
        let written = stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush());
        written.map_err(|error| {
            // Let a server that just exited be seen as stopped.
            std::thread::sleep(Duration::from_millis(50));
            self.because(format!("the server stopped reading: {error}"))
        })
    }

    /// Sends a request and waits for its answer's `result`, read as `R`; an error answer is its
    /// message, and a result that is not what MCP defines for the method says which member.
    pub(super) fn call<P: Serialize, R: DeserializeOwned>(
        &mut self,
        method: &str,
        params: &P,
    ) -> Result<R, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&Request::new(id, method, params))?;
        loop {
            let line = match self.deadline {
                Some(deadline) => self
                    .lines
                    .recv_timeout(deadline.saturating_duration_since(Instant::now())),
                None => self
                    .lines
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected),
            };
            let line = match line {
                Ok(Ok(line)) => line,
                Ok(Err(why)) => return Err(self.because(why)),
                Err(RecvTimeoutError::Timeout) => {
                    return Err(self.because(format!(
                        "the server did not answer {method} within {} s \
                         ([harness] mcp_tools_timeout)",
                        self.timeout.as_secs_f64()
                    )));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let status = self
                        .child
                        .try_wait()
                        .ok()
                        .flatten()
                        .map_or(String::new(), |status| format!(" ({status})"));
                    return Err(self.because(format!(
                        "the server stopped before it answered {method}{status}"
                    )));
                }
            };
            let Ok(message) = serde_json::from_str::<Message>(&line) else {
                continue;
            };
            match message {
                Message::Response(answer) if answer.id == Some(RpcId::Number(id)) => {
                    return serde_json::from_str::<Response<R>>(&line)
                        .map_err(|error| {
                            format!("the answer to {method} is not what MCP defines: {error}")
                        })?
                        .into_result()
                        .map_err(|error| {
                            format!("the server refused {method}: {}", error.message)
                        });
                }
                // A server's own request is answered when it is a ping and passed over otherwise.
                Message::Request(asked) if asked.method == "ping" => {
                    self.send(&Response::<Pong>::ok(asked.id, Pong {}))?;
                }
                _ => {}
            }
        }
    }

    /// MCP's first request.
    pub(super) fn initialize(&mut self) -> Result<InitializeResult, String> {
        self.call(
            "initialize",
            &InitializeParams::new(PROTOCOL_VERSION, "ai6", env!("CARGO_PKG_VERSION")),
        )
    }
}

/// Reads `stdout` a line at a time; a line past `bytes` ends the reading with the setting named.
fn read_lines(stdout: impl Read, bytes: Limit, lines: &mpsc::Sender<Result<String, String>>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut line = Vec::new();
        let most = bytes.get().unwrap_or(u64::MAX);
        let read = (&mut reader).take(most).read_until(b'\n', &mut line);
        match read {
            Ok(0) | Err(_) => return,
            Ok(_) if line.last() != Some(&b'\n') && line.len() as u64 >= most => {
                let _ = lines.send(Err(format!(
                    "the server sent a line longer than {most} bytes ([harness] mcp_tools_bytes)"
                )));
                return;
            }
            Ok(_) => {
                let text = String::from_utf8_lossy(&line).trim_end().to_owned();
                if lines.send(Ok(text)).is_err() {
                    return;
                }
            }
        }
    }
}

/// Starts each server of `loadout` as a harness in `directory` with `environment` would, asks it to
/// `initialize` and stops it. A required one that does not answer is the error, which ends the Run;
/// an `optional` one is only written on the timeline. Both are masked and on the timeline as a
/// harness's own report is.
pub(super) async fn check_run(
    state: &DaemonState,
    mission_id: &str,
    loadout: &RunLoadout,
    environment: &BTreeMap<String, String>,
    directory: &str,
) -> Result<(), String> {
    let harness = &state.station.limits().harness;
    let (timeout, bytes) = (harness.mcp_tools_timeout, harness.mcp_tools_bytes);
    let (asked, environment, directory) =
        (loadout.clone(), environment.clone(), directory.to_owned());
    let answered = tokio::task::spawn_blocking(move || {
        let there = Some(Path::new(&directory)).filter(|path| path.is_dir());
        asked.verify_answered(|server| {
            let command = server.command_in(&directory);
            Server::start(&command, &environment, there, timeout, bytes)?
                .initialize()
                .map(drop)
        })
    })
    .await
    .map_err(|error| format!("the MCP servers could not be asked: {error}"))?;
    let told = |kind: &str, words: &str| {
        let words = credentials::mask(state, mission_id, words);
        let event = AgentEvent {
            kind: kind.to_owned(),
            text: Some(words.clone()),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        };
        loadout_run::note_server_event(state, mission_id, &event);
        words
    };
    match answered {
        Ok(optional) => {
            for line in &optional {
                told(SERVER_OPTIONAL_MISSING, line);
            }
            Ok(())
        }
        Err(reason) => Err(told("failed", &reason)),
    }
}

#[cfg(test)]
mod tests {
    use guatiao::Provider;
    use guatiao::library::{Object, ProviderError, Registry};

    use super::super::placement_tests::{empty_book, pinned_brief};
    use super::super::test_support::test_state;
    use super::super::{schedule_intake_once, schedule_queued_once};
    use super::*;
    use crate::TimelineDetailKey;
    use crate::directorates::m::mission::MissionState;
    use crate::directorates::q::terminal::AgentTerminal;
    use crate::directorates::section_00::agent::{
        AgentHandler, AgentHandlerOffers, AgentResume, AgentStart,
    };
    use crate::directorates::section_00::loadout::{
        LoadoutMcp, LoadoutSupport, SERVER_MISSING, SERVER_UNVERIFIED,
    };

    /// A handler that hands its harness the servers and cannot say which attached. No test here
    /// gets as far as starting it.
    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-mute", name = "Mock mute", crate = crate::guatiao)]
    pub(super) struct MockMute;

    impl AgentHandler for MockMute {
        fn start(
            &self,
            _: AgentStart,
            _: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn coqui_acp_provider::AgentSession>, ProviderError> {
            unreachable!("its server does not answer")
        }

        fn resume(
            &self,
            _: AgentResume,
            _: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn coqui_acp_provider::AgentSession>, ProviderError> {
            unreachable!("nothing is resumed here")
        }

        fn loadout_support(&self) -> Result<LoadoutSupport, ProviderError> {
            Ok(LoadoutSupport {
                mcp_attach: Some("it reports no server status".to_owned()),
                ..LoadoutSupport::full()
            })
        }
    }

    impl AgentHandlerOffers for MockMute {}

    crate::guatiao::local_providers!(
        id = "ai6-mute-providers",
        version = "0.0.0",
        providers = [MockMute, crate::station::plugins::testing::MockPty]
    );

    fn loadout(command: &[&str], optional: bool) -> RunLoadout {
        RunLoadout {
            mcp_servers: vec![LoadoutMcp {
                name: "files".to_owned(),
                command: command.iter().map(|part| (*part).to_owned()).collect(),
                deny: Vec::new(),
                optional,
            }],
            sandbox: None,
            accepted: Vec::new(),
        }
    }

    fn path() -> BTreeMap<String, String> {
        BTreeMap::from([("PATH".to_owned(), std::env::var("PATH").unwrap_or_default())])
    }

    fn noted(state: &DaemonState, action: &str) -> Vec<String> {
        state
            .intake
            .timeline_events("G")
            .unwrap()
            .iter()
            .filter(|event| event.action == action)
            .filter_map(|event| event.detail.get(TimelineDetailKey::Reason).cloned())
            .collect()
    }

    // `git --version` is on every machine these run on, and speaks no MCP.
    const SILENT: &[&str] = &["git", "--version"];

    #[tokio::test]
    async fn a_required_server_that_does_not_answer_is_named_with_the_reason() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-agent\"\n");
        let directory = root.path().display().to_string();
        let reason = check_run(
            &state,
            "mission-1",
            &loadout(SILENT, false),
            &path(),
            &directory,
        )
        .await
        .unwrap_err();
        assert!(reason.starts_with(SERVER_MISSING), "{reason}");
        assert!(
            reason.contains("\"files\"") && reason.contains("the server stopped"),
            "{reason}"
        );
        assert_eq!(noted(&state, SERVER_MISSING), [reason]);
    }

    #[tokio::test]
    async fn an_optional_server_that_does_not_answer_is_written_and_the_run_goes_on() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-agent\"\n");
        let directory = root.path().display().to_string();
        check_run(
            &state,
            "mission-1",
            &loadout(SILENT, true),
            &path(),
            &directory,
        )
        .await
        .unwrap();
        let said = noted(&state, SERVER_OPTIONAL_MISSING);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("\"files\""), "{said:?}");
        assert!(noted(&state, SERVER_MISSING).is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_server_is_asked_in_the_runs_directory_with_its_environment() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-agent\"\n");
        std::fs::write(
            root.path().join("server.sh"),
            r#"{ pwd -P; printf '%s\n' "$TOKEN"; } > seen
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  printf '{"jsonrpc":"2.0","id":%s,"result":{"serverInfo":{"name":"s"}}}\n' "$id"
done
"#,
        )
        .unwrap();
        let mut environment = path();
        environment.insert("TOKEN".to_owned(), "given".to_owned());
        let directory = root.path().display().to_string();
        check_run(
            &state,
            "mission-1",
            &loadout(&["sh", "$WORKTREE/server.sh"], false),
            &environment,
            &directory,
        )
        .await
        .unwrap();
        let seen = std::fs::read_to_string(root.path().join("seen")).unwrap();
        let there = root.path().canonicalize().unwrap();
        assert_eq!(seen, format!("{}\ngiven\n", there.display()));
        assert!(noted(&state, SERVER_MISSING).is_empty());
    }

    /// A Station whose Agent's handler cannot say what attached, with the brief placed that asks for
    /// the loadout `served`; `catalog` declares it.
    fn placed(root: &Path, catalog: &str) -> (DaemonState, String) {
        let mut state = empty_book(root, "[agent.007]\nhandler = \"mock-mute\"\n");
        let mut registry = Registry::new("ai6-mute", env!("CARGO_PKG_VERSION"));
        registry
            .register_local("ai6-mute-providers", library)
            .unwrap();
        state.plugins = Arc::new(crate::station::plugins::Plugins::from_registry(registry));
        state.station = crate::station::server::StationConfig::default()
            .into_builder()
            .loadouts(
                crate::directorates::q::LoadoutCatalog::from_text(
                    crate::bootstrap::format::Format::Toml,
                    catalog,
                )
                .unwrap(),
            )
            .build();
        // Placement reads what this Station says it has: say it again, with the handler above.
        super::super::publish_station_check_in(&state);
        let mut brief = pinned_brief(&format!("mute-{}", std::process::id()), &[]);
        brief.agent = Some("007".to_owned());
        brief.data.loadouts = Some(vec!["served".to_owned()]);
        state.intake.submit_brief(&brief).unwrap();
        (state, brief.key())
    }

    #[tokio::test]
    async fn a_mission_whose_server_does_not_answer_fails_before_its_harness_starts() {
        let root = tempfile::tempdir().unwrap();
        let (state, key) = placed(
            root.path(),
            "[loadout.served]\nmcp = [\"files\"]\n[mcp.files]\ncommand = [\"git\", \"--version\"]\n",
        );
        schedule_intake_once(&state);
        schedule_queued_once(&state).await;
        let mission = super::super::tests::mission_state(&state, &key);
        assert_eq!(mission.state, MissionState::Failed);
        let why = mission.failure.expect("it says why");
        assert!(
            why.contains(SERVER_MISSING) && why.contains("\"files\""),
            "{why}"
        );
        assert_eq!(noted(&state, SERVER_MISSING).len(), 1);
        assert!(noted(&state, SERVER_UNVERIFIED).is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_server_that_quotes_a_leased_secret_has_it_masked() {
        const PLANTED: &str = "planted-credential-0123456789";
        let root = tempfile::tempdir().unwrap();
        let script = root.path().join("server.sh");
        std::fs::write(
            &script,
            "echo \"the token $PLANTED is no good\" >&2\nexit 3\n",
        )
        .unwrap();
        let secrets = root.path().join("secrets");
        std::fs::create_dir_all(&secrets).unwrap();
        std::fs::write(secrets.join("planted"), format!("{PLANTED}\n")).unwrap();
        let (mut state, key) = placed(
            root.path(),
            &format!(
                "[loadout.served]\nmcp = [\"files\"]\nsecrets = [\"planted\"]\n\
                 [mcp.files]\ncommand = [\"sh\", {:?}]\n[secret.planted]\nenv = \"PLANTED\"\n",
                script.display().to_string()
            ),
        );
        state.station.credentials = state
            .station
            .credentials
            .clone()
            .into_builder()
            .secrets_dir(&secrets)
            .build();
        schedule_intake_once(&state);
        schedule_queued_once(&state).await;
        let why = super::super::tests::mission_state(&state, &key)
            .failure
            .expect("it says why");
        assert!(why.contains("the token "), "the server's own reason: {why}");
        assert!(!why.contains(PLANTED), "{why}");
        let said = noted(&state, SERVER_MISSING);
        assert!(said.iter().all(|line| !line.contains(PLANTED)), "{said:?}");
    }
}
