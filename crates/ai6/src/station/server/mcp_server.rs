//! A stdio MCP server the Station starts itself and stops again: to list its tools, or to see
//! that it answers before a Run whose handler cannot say which servers attached.
//!
//! `[harness] mcp_tools_timeout` bounds the talk with one server and `mcp_tools_bytes` each line
//! it sends; each refusal names its setting.

use std::collections::BTreeMap;
use std::path::Path;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use rmcp::model::{
    ClientCapabilities, ClientConfig, ClientRequest, Implementation, InitializeResult,
    ListToolsRequest, ListToolsResult, PaginatedRequestParams, ProtocolVersion, ServerPeerInfo,
    ServerResult,
};
use rmcp::service::{ClientInitializeError, RunningService, ServiceError};
use rmcp::transport::async_rw::AsyncRwTransport;
use rmcp::{RoleClient, ServiceExt};
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf};
use tokio::process::{Child, ChildStdout, Command};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout, timeout_at};

use super::{DaemonState, credentials, loadout_run};
use crate::AgentEvent;
use crate::bounds::{Limit, TimeLimit};
use crate::directorates::section_00::loadout::{RunLoadout, SERVER_OPTIONAL_MISSING};
use crate::directorates::section_00::programs;

/// The most of a server's error output kept for a failure's reason.
const STDERR_TAIL: usize = 4096;
/// How long to wait for a server that has stopped to have said all it will, though not on a
/// process it left behind that holds a pipe.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// A server's output, ended once a line of it passes `most` bytes: rmcp would drop such a line
/// and wait on.
struct Lines {
    output: ChildStdout,
    most: u64,
    line: u64,
    too_long: Arc<AtomicBool>,
}

impl AsyncRead for Lines {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buffer.filled().len();
        ready!(Pin::new(&mut self.output).poll_read(context, buffer))?;
        for byte in &buffer.filled()[before..] {
            self.line += 1;
            if self.line > self.most {
                self.too_long.store(true, Ordering::Release);
                return Poll::Ready(Err(std::io::Error::other("a line is too long")));
            }
            if *byte == b'\n' {
                self.line = 0;
            }
        }
        Poll::Ready(Ok(()))
    }
}

/// Why a server did not give an answer.
enum Failure {
    Late,
    Refused(String),
    Invalid(String),
    Stopped,
}

/// A server's process, which its failures are told from.
struct Process {
    child: Child,
    too_long: Arc<AtomicBool>,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_reader: Option<JoinHandle<()>>,
    timeout: TimeLimit,
    bytes: Limit,
}

/// A started server that has made MCP's handshake. Dropping it ends it.
// Only the tool listing, a `publisher` part, asks a server anything after the handshake.
#[cfg_attr(not(feature = "publisher"), allow(dead_code))]
pub(super) struct Server {
    process: Process,
    client: RunningService<RoleClient, ClientConfig>,
    deadline: Option<Instant>,
}

/// `work`'s answer, or `None` when `deadline` passed first.
async fn within<F: Future>(deadline: Option<Instant>, work: F) -> Option<F::Output> {
    match deadline {
        Some(deadline) => timeout_at(deadline, work).await.ok(),
        None => Some(work.await),
    }
}

/// The member a `result` that is not the method's lacks or has wrong.
fn invalid<R: DeserializeOwned>(result: ServerResult) -> Result<R, Failure> {
    match result {
        ServerResult::CustomResult(result) => result
            .result_as()
            .map_err(|error| Failure::Invalid(format!(": {error}"))),
        _ => Err(Failure::Invalid(String::new())),
    }
}

impl Process {
    /// Ends the server and says why `method` got no answer, with the tail of what it wrote to
    /// its error output, which is often the reason itself.
    async fn failed(&mut self, method: &str, failure: Failure) -> String {
        // A server that has stopped is waited for, so its status is told.
        let status = match failure {
            Failure::Stopped => timeout(LAST_WORDS, self.child.wait()).await.ok(),
            _ => None,
        };
        let _ = self.child.kill().await;
        if let Some(reader) = self.stderr_reader.take() {
            let _ = timeout(LAST_WORDS, reader).await;
        }
        let reason = match failure {
            _ if self.too_long.load(Ordering::Acquire) => format!(
                "the server sent a line longer than {} bytes ([harness] mcp_tools_bytes)",
                self.bytes.get().unwrap_or(u64::MAX)
            ),
            Failure::Late => format!(
                "the server did not answer {method} within {} s ([harness] mcp_tools_timeout)",
                self.timeout.as_secs_f64()
            ),
            Failure::Refused(message) => format!("the server refused {method}: {message}"),
            Failure::Invalid(why) => {
                format!("the answer to {method} is not what MCP defines{why}")
            }
            Failure::Stopped => {
                let status = status
                    .and_then(Result::ok)
                    .map_or(String::new(), |status| format!(" ({status})"));
                format!("the server stopped before it answered {method}{status}")
            }
        };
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
}

impl Server {
    /// Starts `command` with `environment` and nothing else, in `directory` when one is given,
    /// and makes MCP's handshake with it: the server, and what it says it is. Called on a
    /// runtime, which carries the talk with it.
    pub(super) async fn start(
        command: &[String],
        environment: &BTreeMap<String, String>,
        directory: Option<&Path>,
        timeout: TimeLimit,
        bytes: Limit,
    ) -> Result<(Self, Arc<ServerPeerInfo>), String> {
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
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(directory) = directory {
            spawned.current_dir(directory);
        }
        let mut child = spawned
            .spawn()
            .map_err(|error| format!("{program} could not be started: {error}"))?;
        let (Some(output), Some(input)) = (child.stdout.take(), child.stdin.take()) else {
            return Err("the server has no input and output to speak over".to_owned());
        };
        let too_long = Arc::new(AtomicBool::new(false));
        let lines = Lines {
            output,
            most: bytes.get().unwrap_or(u64::MAX),
            line: 0,
            too_long: too_long.clone(),
        };
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let stderr_reader = child.stderr.take().map(|mut output| {
            let kept = stderr.clone();
            tokio::spawn(async move {
                let mut chunk = [0_u8; 1024];
                while let Ok(read @ 1..) = output.read(&mut chunk).await {
                    if let Ok(mut kept) = kept.lock() {
                        kept.extend_from_slice(&chunk[..read]);
                        let over = kept.len().saturating_sub(STDERR_TAIL);
                        kept.drain(..over);
                    }
                }
            })
        });
        let mut process = Process {
            child,
            too_long,
            stderr,
            stderr_reader,
            timeout,
            bytes,
        };
        let deadline = timeout.get().map(|limit| Instant::now() + limit);
        let transport = AsyncRwTransport::new(lines, input).with_max_line_length(usize::MAX);
        let hello = ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("ai6", env!("CARGO_PKG_VERSION")),
        )
        .with_protocol_version(ProtocolVersion::V_2025_06_18);
        let failure = match within(deadline, hello.serve(transport)).await {
            None => Failure::Late,
            Some(Ok(client)) => match client.peer_info() {
                Some(info) => {
                    let server = Self {
                        process,
                        client,
                        deadline,
                    };
                    return Ok((server, info));
                }
                None => Failure::Stopped,
            },
            Some(Err(ClientInitializeError::JsonRpcError(error))) => {
                Failure::Refused(error.message.into_owned())
            }
            Some(Err(ClientInitializeError::ExpectedInitResult(Some(result)))) => {
                invalid::<InitializeResult>(result)
                    .err()
                    .unwrap_or_else(|| Failure::Invalid(String::new()))
            }
            // Its end, seen reading or writing.
            Some(Err(
                ClientInitializeError::ConnectionClosed(_)
                | ClientInitializeError::TransportError { .. },
            )) => Failure::Stopped,
            Some(Err(other)) => Failure::Invalid(format!(": {other}")),
        };
        Err(process.failed("initialize", failure).await)
    }

    /// One page of `tools/list`, from `cursor`.
    #[cfg_attr(not(feature = "publisher"), allow(dead_code))]
    pub(super) async fn tools(
        &mut self,
        cursor: Option<String>,
    ) -> Result<ListToolsResult, String> {
        let page = PaginatedRequestParams::default().with_cursor(cursor);
        let request = ClientRequest::ListToolsRequest(ListToolsRequest::with_param(page));
        let failure = match within(self.deadline, self.client.send_request(request)).await {
            None => Failure::Late,
            Some(Ok(ServerResult::ListToolsResult(page))) => return Ok(page),
            Some(Ok(other)) => match invalid(other) {
                Ok(page) => return Ok(page),
                Err(failure) => failure,
            },
            Some(Err(ServiceError::McpError(error))) => {
                Failure::Refused(error.message.into_owned())
            }
            Some(Err(_)) => Failure::Stopped,
        };
        Err(self.process.failed("tools/list", failure).await)
    }

    /// Ends the server and waits for it.
    pub(super) async fn stop(mut self) {
        let _ = self.process.child.kill().await;
    }
}

/// How long a required server that did not answer is left before it is asked again.
const PAUSES: [Duration; 3] = if cfg!(test) {
    [Duration::from_millis(10); 3]
} else {
    [
        Duration::from_secs(1),
        Duration::from_secs(3),
        Duration::from_secs(6),
    ]
};

/// Starts each server of `loadout` as a harness in `directory` with `environment` would, asks it to
/// `initialize` and stops it. A required one is asked a few times, and when it never answers that is
/// the error, for which the start is tried again; an `optional` one is asked once and only written on
/// the timeline. Both are masked and on the timeline as a harness's own report is.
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
            crate::http::block_on(async {
                let pauses: &[Duration] = if server.optional { &[] } else { &PAUSES };
                let mut pauses = pauses.iter();
                loop {
                    match Server::start(&command, &environment, there, timeout, bytes).await {
                        Ok((server, _)) => {
                            server.stop().await;
                            return Ok(());
                        }
                        Err(why) => match pauses.next() {
                            Some(pause) => tokio::time::sleep(*pause).await,
                            None => return Err(why),
                        },
                    }
                }
            })?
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
  printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{},"serverInfo":{"name":"s","version":"1"}}}\n' "$id"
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

    /// Why the queued Mission `key` waits, with its next try set.
    fn waits_for(state: &DaemonState, key: &str) -> String {
        let entry = super::super::queue_entries(state)
            .into_iter()
            .find(|entry| entry.mission_id == key)
            .expect("it is queued");
        assert_eq!(entry.failures, 1);
        assert!(entry.retry_in_secs.is_some() && !entry.needs_person);
        entry.waiting.expect("it says why")
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_required_server_away_for_a_moment_is_asked_again() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-agent\"\n");
        std::fs::write(
            root.path().join("server.sh"),
            r#"[ -e there ] || { : > there; exit 1; }
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{},"serverInfo":{"name":"s","version":"1"}}}\n' "$id"
done
"#,
        )
        .unwrap();
        let directory = root.path().display().to_string();
        check_run(
            &state,
            "mission-1",
            &loadout(&["sh", "$WORKTREE/server.sh"], false),
            &path(),
            &directory,
        )
        .await
        .unwrap();
        assert!(noted(&state, SERVER_MISSING).is_empty());
    }

    #[tokio::test]
    async fn a_mission_whose_server_does_not_answer_is_tried_again_and_starts_no_harness() {
        let root = tempfile::tempdir().unwrap();
        let (state, key) = placed(
            root.path(),
            "[loadout.served]\nmcp = [\"files\"]\n[mcp.files]\ncommand = [\"git\", \"--version\"]\n",
        );
        schedule_intake_once(&state);
        schedule_queued_once(&state).await;
        let mission = super::super::tests::mission_state(&state, &key);
        assert_eq!(mission.state, MissionState::Queued);
        let why = waits_for(&state, &key);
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
        let why = waits_for(&state, &key);
        assert!(why.contains("the token "), "the server's own reason: {why}");
        assert!(!why.contains(PLANTED), "{why}");
        let said = noted(&state, SERVER_MISSING);
        assert!(said.iter().all(|line| !line.contains(PLANTED)), "{said:?}");
    }
}
