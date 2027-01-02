//! Test doubles and helpers used by the tests of several modules.

use super::*;
use crate::Source;
use crate::directorates::q::safehouse::{
    ChangeLog, SafeHouseInfo, SafeHouseProvider, SafeHouseRun,
};
use crate::directorates::q::terminal::{ExitInfo, Terminal, TerminalRun};
use crate::directorates::registry::cables::CablePolicy;
use crate::directorates::registry::store::FileRegistry;
use crate::directorates::section_00::agent::{
    AgentHandler, AgentHandlerOffers, AgentResume, AgentStart,
};
use crate::guatiao::library::{Object, ProviderError, Registry};
use crate::guatiao::{FromValue, Provider, Status, ToValue, Value};
use coqui_acp_api::{LimitHit, LimitKind, Spend, UsageReport};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicI64;

pub(super) fn no_transports() -> Arc<Transports> {
    Arc::new(Transports::build(
        &Theaters::default(),
        &plugins::Plugins::scan(&[]),
    ))
}

pub(super) fn no_op_cables() -> Arc<CableRelay> {
    Arc::new(CableRelay::new(
        Arc::new(FileRegistry::scratch()),
        CablePolicy::default(),
        Vec::new,
        BTreeMap::new(),
    ))
}

pub(super) async fn wait_for_event(state: &DaemonState, mission_id: &str) -> AgentEvent {
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            if let Some(event) = pop_event(state, mission_id) {
                return event;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("daemon should queue the Run event")
}

#[derive(Default, Provider)]
#[provider(AgentHandler, id = "mock-agent", name = "Mock Agent", crate = crate::guatiao)]
struct MockHandler;

impl AgentHandler for MockHandler {
    fn start(
        &self,
        _request: AgentStart,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        std::thread::sleep(std::time::Duration::from_millis(100));
        Ok(MockRun::new(
            RunId::try_new("provider-id-007")
                .map_err(|error| test_provider_error(&error.to_string()))?,
            "blocked",
        )
        .into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Ok(MockRun::new(request.run_id, "completed").into_object())
    }
}

impl AgentHandlerOffers for MockHandler {}

pub(super) struct MockRun {
    pub(super) run_id: RunId,
    pub(super) events: Mutex<VecDeque<AgentEvent>>,
}

impl MockRun {
    pub(super) fn new(run_id: RunId, event: &str) -> Self {
        Self::with_event(
            run_id,
            AgentEvent {
                kind: event.to_owned(),
                text: None,
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            },
        )
    }

    pub(super) fn with_event(run_id: RunId, event: AgentEvent) -> Self {
        Self {
            run_id,
            events: Mutex::new(VecDeque::from([event])),
        }
    }
}

/// What a [`MockDeniedHandler`] is built with: an Agent's `handler_settings`, as a handler
/// that takes them is.
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema, Debug, Clone, Default)]
#[map(crate = crate::guatiao, deny_unknown_fields)]
pub(super) struct MockDeniedConfig {
    #[schema(section = "agent")]
    #[map(default)]
    allowed_tools: Vec<String>,
    #[schema(section = "agent")]
    command: Option<String>,
}

/// A provider whose harness refuses calls of `Write` and `Bash` in a turn that then says so and
/// completes without saying it again,
/// and which reports each line of its settings as a notice.
#[derive(Provider)]
#[provider(
    AgentHandler,
    id = "mock-denied",
    name = "Mock Denied",
    crate = crate::guatiao,
    config = MockDeniedConfig
)]
pub(super) struct MockDeniedHandler {
    notice: String,
}

impl TryFrom<MockDeniedConfig> for MockDeniedHandler {
    type Error = ProviderError;

    fn try_from(config: MockDeniedConfig) -> Result<Self, ProviderError> {
        let mut lines = Vec::new();
        if !config.allowed_tools.is_empty() {
            lines.push(format!("allowed_tools = {:?}", config.allowed_tools));
        }
        if let Some(command) = &config.command {
            lines.push(format!("command = {command:?}"));
        }
        Ok(Self {
            notice: lines.join(
                "
",
            ),
        })
    }
}

impl AgentHandler for MockDeniedHandler {
    fn start(
        &self,
        _request: AgentStart,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let event = |kind: &str, text: &str| AgentEvent {
            kind: kind.to_owned(),
            text: Some(text.to_owned()),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        };
        Ok(MockRun {
            run_id: RunId::try_new("provider-id-denied")
                .map_err(|error| test_provider_error(&error.to_string()))?,
            events: Mutex::new(VecDeque::from([
                AgentEvent {
                    data: Some(
                        br#"[{"tool":"Write","target":"/work/a.txt"},{"tool":"Bash"}]"#.to_vec(),
                    ),
                    ..event(DENIED_EVENT, "Write, Bash")
                },
                event("text", "Two calls were refused; "),
                event("text", "the rest is finished."),
                AgentEvent::new("completed", None),
            ])),
        }
        .into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let mut run = MockRun::new(request.run_id, "completed");
        if let Ok(events) = run.events.get_mut()
            && !self.notice.is_empty()
        {
            events.push_front(AgentEvent {
                kind: "notice".to_owned(),
                text: Some(self.notice.clone()),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            });
        }
        Ok(run.into_object())
    }

    fn weakenings(
        &self,
    ) -> Result<Vec<crate::station::settings_status::SettingsNotice>, ProviderError> {
        Ok(self
            .notice
            .lines()
            .map(|line| {
                crate::station::settings_status::SettingsNotice::fallback(
                    crate::station::settings_status::NoticeKind::Unavailable,
                    line,
                )
            })
            .collect())
    }
}

impl AgentHandlerOffers for MockDeniedHandler {}

/// A gateway that accepts every publication and sends each `(path, body)` down the channel;
/// it runs until the test process ends.
#[cfg(feature = "publisher")]
pub(super) fn recording_gateway() -> (
    String,
    std::sync::mpsc::Receiver<(String, serde_json::Value)>,
) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Ok(clone) = stream.try_clone() else {
                continue;
            };
            let mut reader = BufReader::new(clone);
            let mut request_line = String::new();
            let mut length = 0;
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            if reader.read_exact(&mut body).is_err() {
                continue;
            }
            let path = request_line
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned();
            let response = if path.starts_with("/v1/station/inputs/next") {
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            } else if path == "/v1/station/runs" {
                "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 19\r\nConnection: close\r\n\r\n{\"next_sequence\":1}"
            } else {
                "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            };
            let _ = stream.write_all(response.as_bytes());
            if !path.starts_with("/v1/station/inputs/next") {
                let body = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
                let _ = sender.send((path, body));
            }
        }
    });
    (origin, receiver)
}

/// Reads publications until `wanted` matches one, and answers it; a publication comes from
/// another thread, so this waits as long as a loaded machine may need.
#[cfg(feature = "publisher")]
pub(super) fn wait_for_publication(
    requests: &std::sync::mpsc::Receiver<(String, serde_json::Value)>,
    mut wanted: impl FnMut(&str, &serde_json::Value) -> bool,
) -> Option<serde_json::Value> {
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        let (path, body) = requests.recv_timeout(left).ok()?;
        if wanted(&path, &body) {
            return Some(body);
        }
    }
    None
}

#[tokio::test]
async fn a_finished_runs_events_are_filed_as_its_context_when_its_harness_keeps_none() {
    let root = tempfile::tempdir().unwrap();
    let state = test_state(root.path(), "", "[agent.007]\nhandler = \"mock-denied\"\n");
    start_mission_by_id(&state, "mission-1").await;
    wait_for_done(&state, "mission-1").await;
    let mission = mission_state(&state, "mission-1");
    let run = mission.run_ids[0].as_str().to_owned();
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    let context = loop {
        if let Some(context) = state.intake.run_context(&run).unwrap() {
            break context;
        }
        assert!(std::time::Instant::now() < deadline, "no context was filed");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(
        context.owner,
        ContextOwner::Mission {
            operation: mission.operation_id.clone().unwrap(),
            mission: "mission-1".to_owned(),
        }
    );
    assert_eq!(context.handler, "mock-denied");
    assert_eq!(
        context.source,
        crate::directorates::registry::contexts::ContextSource::Events
    );
    assert!(
        context.content.contains("\"kind\":\"completed\""),
        "{}",
        context.content
    );
}

/// The reset time the limited mock reports, unless its Agent sets `MOCK_LIMIT_RESET=none`.
pub(super) const MOCK_RESET: i64 = 1_790_000_000;

/// A provider whose first turn ends at a usage limit and whose resumed turn completes.
#[derive(Default, Provider)]
#[provider(AgentHandler, id = "mock-limit", name = "Mock Limit", crate = crate::guatiao)]
struct MockLimitedHandler;

impl AgentHandler for MockLimitedHandler {
    fn start(
        &self,
        request: AgentStart,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let resets_at = match request.environment.get("MOCK_LIMIT_RESET") {
            Some(value) if value == "none" => None,
            _ => Some(MOCK_RESET),
        };
        Ok(MockRun::with_event(
            RunId::try_new("provider-id-limited")
                .map_err(|error| test_provider_error(&error.to_string()))?,
            AgentEvent {
                kind: LIMIT_EVENT.to_owned(),
                text: Some("usage limit reached".to_owned()),
                data: None,
                limit: Some({
                    let mut hit = LimitHit::new(0);
                    hit.bucket = Some("five_hour".to_owned());
                    hit.resets_at = resets_at;
                    hit.retry_after = request
                        .environment
                        .get("MOCK_LIMIT_RETRY_AFTER")
                        .and_then(|secs| secs.parse().ok())
                        .map(Duration::from_secs);
                    hit
                }),
                tools: Vec::new(),
                report: None,
            },
        )
        .into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        assert!(
            request.message.is_some(),
            "a Run resumed after a limit is told to carry on"
        );
        Ok(MockRun::new(request.run_id, "completed").into_object())
    }
}

impl AgentHandlerOffers for MockLimitedHandler {}

/// A provider whose Run ends at a full context window: every Run when its Agent sets
/// `MOCK_WINDOW=always`, else only the first of its Mission (`MOCK_WINDOW_KEY` names the test),
/// and the next Run completes.
#[derive(Default, Provider)]
#[provider(AgentHandler, id = "mock-window", name = "Mock Window", crate = crate::guatiao)]
struct MockWindowHandler;

impl AgentHandler for MockWindowHandler {
    fn start(
        &self,
        request: AgentStart,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        static SEEN: std::sync::OnceLock<Mutex<std::collections::BTreeSet<String>>> =
            std::sync::OnceLock::new();
        let key = format!(
            "{}/{}",
            request
                .environment
                .get("MOCK_WINDOW_KEY")
                .map(String::as_str)
                .unwrap_or_default(),
            request.mission_id
        );
        let first = SEEN.get_or_init(Mutex::default).lock().unwrap().insert(key);
        let always = request.environment.get("MOCK_WINDOW").map(String::as_str) == Some("always");
        let run_id = RunId::try_new(if first {
            "provider-id-window-1"
        } else {
            "provider-id-window-2"
        })
        .map_err(|error| test_provider_error(&error.to_string()))?;
        if !(first || always) {
            return Ok(MockRun::new(run_id, "completed").into_object());
        }
        Ok(MockRun::with_event(
            run_id,
            AgentEvent {
                kind: LIMIT_EVENT.to_owned(),
                text: Some("prompt is too long".to_owned()),
                data: None,
                limit: Some(
                    LimitHit::new(0)
                        .kind(LimitKind::ContextWindow)
                        .continuable(false),
                ),
                tools: Vec::new(),
                report: None,
            },
        )
        .into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Ok(MockRun::new(request.run_id, "completed").into_object())
    }
}

impl AgentHandlerOffers for MockWindowHandler {}

/// A provider whose Run fills its context window once and declares compaction: asked to
/// compact it reports a boundary, and any other message completes the turn.
#[derive(Default, Provider)]
#[provider(AgentHandler, id = "mock-window-compact", name = "Mock Window Compact", crate = crate::guatiao)]
struct MockWindowCompactHandler;

impl AgentHandler for MockWindowCompactHandler {
    fn start(
        &self,
        _request: AgentStart,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let run_id = RunId::try_new("provider-id-window-compact")
            .map_err(|error| test_provider_error(&error.to_string()))?;
        let mut full = AgentEvent::new(LIMIT_EVENT, Some("prompt is too long".to_owned()));
        full.limit = Some(
            LimitHit::new(0)
                .kind(LimitKind::ContextWindow)
                .continuable(false),
        );
        Ok(WindowCompactRun {
            run: MockRun::with_event(run_id, full),
        }
        .into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Ok(MockRun::new(request.run_id, "completed").into_object())
    }

    fn session_commands(&self) -> Result<crate::SessionCommands, ProviderError> {
        Ok(crate::SessionCommands {
            compact: true,
            clear: false,
            unsupported_because: None,
        })
    }
}

impl AgentHandlerOffers for MockWindowCompactHandler {}

/// A [`MockRun`] that answers a compact command with a boundary.
struct WindowCompactRun {
    run: MockRun,
}

impl AgentSession for WindowCompactRun {
    fn session_id(&self) -> Result<Option<String>, ProviderError> {
        self.run.session_id()
    }

    fn send_message(&self, message: AgentMessage) -> Result<(), ProviderError> {
        let mut events = self.run.events.lock().unwrap();
        if let Some(crate::SessionCommand::Compact { .. }) =
            crate::SessionCommand::parse(&message.text).unwrap()
        {
            events.push_back(
                crate::SessionChange {
                    tokens_before: Some(190_000),
                    tokens_after: Some(21_000),
                    ..crate::SessionChange::default()
                }
                .event(crate::COMPACTED_EVENT, None),
            );
        } else {
            RECORDED_MESSAGES
                .lock()
                .unwrap()
                .push((self.run.run_id.to_string(), message.text));
        }
        events.push_back(AgentEvent::new("completed", None));
        Ok(())
    }

    fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
        self.run.next_event(timeout_ms)
    }

    fn interrupt(&self) -> Result<(), ProviderError> {
        Ok(())
    }

    fn close(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

/// A provider whose Run reports the cumulative usage listed in its Agent's
/// `MOCK_USAGE` (`input:output:cost_micro_usd`, comma separated) and then stays quiet.
#[derive(Default, Provider)]
#[provider(AgentHandler, id = "mock-spend", name = "Mock Spend", crate = crate::guatiao)]
struct MockSpendHandler;

impl AgentHandler for MockSpendHandler {
    fn start(
        &self,
        request: AgentStart,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let reports = request
            .environment
            .get("MOCK_USAGE")
            .map(String::as_str)
            .unwrap_or_default();
        let events = reports
            .split(',')
            .filter(|report| !report.is_empty())
            .map(|report| {
                let figures: Vec<u64> = report
                    .split(':')
                    .map(|figure| figure.parse().unwrap())
                    .collect();
                AgentEvent {
                    kind: "text".to_owned(),
                    text: None,
                    data: None,
                    limit: None,
                    tools: Vec::new(),
                    report: Some({
                        let mut spend = Spend::new("spend");
                        spend.input = figures[0];
                        spend.output = figures[1];
                        spend.cost_micro_usd = Some(figures[2]);
                        let mut report = UsageReport::new();
                        report.spend = Some(spend);
                        report
                    }),
                }
            })
            .collect::<VecDeque<_>>();
        let mut events = events;
        if let Some(tools) = request.environment.get("MOCK_TOOLS") {
            events.push_front(AgentEvent {
                kind: "tool".to_owned(),
                text: None,
                data: None,
                limit: None,
                tools: tools.split(',').map(str::to_owned).collect(),
                report: None,
            });
        }
        let run_id = RunId::try_new("provider-id-spend")
            .map_err(|error| test_provider_error(&error.to_string()))?;
        Ok(MockRun {
            run_id,
            events: Mutex::new(events),
        }
        .into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Ok(MockRun::new(request.run_id, "completed").into_object())
    }
}

impl AgentHandlerOffers for MockSpendHandler {}

impl AgentSession for MockRun {
    fn session_id(&self) -> Result<Option<String>, ProviderError> {
        Ok(Some(self.run_id.to_string()))
    }

    fn send_message(&self, message: AgentMessage) -> Result<(), ProviderError> {
        RECORDED_MESSAGES
            .lock()
            .unwrap()
            .push((self.run_id.to_string(), message.text));
        Ok(())
    }

    fn next_event(&self, _timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
        let event = self
            .events
            .lock()
            .map_err(|_| test_provider_error("mock run lock was poisoned"))?
            .pop_front();
        if event.is_none() {
            // An idle provider waits for its timeout instead of spinning the event pump.
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(event)
    }

    fn interrupt(&self) -> Result<(), ProviderError> {
        Ok(())
    }

    fn close(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

#[derive(Default, Provider)]
#[provider(Terminal, id = "mock-terminal", name = "Mock Terminal", crate = crate::guatiao)]
struct MockTerminalProvider;

impl Terminal for MockTerminalProvider {
    fn spawn(&self, _spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
        Ok(MockTerminalRun.into_object())
    }
}

struct MockTerminalRun;

impl TerminalRun for MockTerminalRun {
    fn pid(&self) -> i64 {
        0
    }

    fn read(&self, _dst: &mut [u8], _timeout_ms: i64) -> Result<i64, ProviderError> {
        Ok(0)
    }

    fn write(&self, _data: &[u8]) -> Result<(), ProviderError> {
        Ok(())
    }

    fn resize(&self, _rows: i64, _cols: i64) -> Result<(), ProviderError> {
        Ok(())
    }

    fn kill(&self) -> Result<(), ProviderError> {
        Ok(())
    }

    fn exit_status(&self, _timeout_ms: i64) -> Result<Value, ProviderError> {
        ExitInfo::default()
            .to_value()
            .map_err(|error| test_provider_error(&error.to_string()))
    }
}

#[derive(Default, Provider)]
#[provider(SafeHouseProvider, id = "mock-safehouse", name = "Mock Safe House", crate = crate::guatiao)]
struct MockSafeHouseProvider;

/// Every Mission a mock safe house was opened for, with the checkpoint it started from.
pub(super) static SAFE_HOUSE_OPENS: Mutex<Vec<(String, Option<SafeHouseCheckpoint>)>> =
    Mutex::new(Vec::new());

/// Whether each Mission's mock safe house was told to allow work on a rewritten base.
pub(super) static SAFE_HOUSE_RELAXED: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());

impl SafeHouseProvider for MockSafeHouseProvider {
    fn open(&self, spec: &Value) -> Result<Object<dyn SafeHouseRun>, ProviderError> {
        let spec = SafeHouseSpec::from_value(spec)
            .map_err(|error| test_provider_error(&error.to_string()))?;
        SAFE_HOUSE_RELAXED
            .lock()
            .unwrap()
            .push((spec.mission_id.clone(), spec.allow_rewritten_base));
        SAFE_HOUSE_OPENS
            .lock()
            .unwrap()
            .push((spec.mission_id.clone(), spec.checkpoint.clone()));
        if spec
            .reopen
            .as_ref()
            .is_some_and(|report| report.path.ends_with("vanished"))
        {
            return Err(test_provider_error("No such file or directory"));
        }
        // A kept safe house is re-attached where its report says it is.
        let path = match &spec.reopen {
            Some(report) => PathBuf::from(&report.path),
            None => Path::new(&spec.state_root)
                .join("safe-houses")
                .join(&spec.mission_id),
        };
        fs::create_dir_all(&path).map_err(|error| test_provider_error(&error.to_string()))?;
        Ok(MockSafeHouse {
            info: SafeHouseInfo {
                path: path.to_string_lossy().into_owned(),
                branch: Some(
                    spec.branch
                        .replace("{operation}", &spec.operation_id)
                        .replace("{id}", &spec.mission_id)
                        .replace("{slug}", &spec.title),
                ),
                base: Some("base0".to_owned()),
                supports_history: true,
                isolated: true,
                detached: false,
                stale_base: None,
            },
        }
        .into_object())
    }
}

/// A Source provider that reports, as a tracker's provider does, the variables its
/// credentials are read from, beside the one its settings name.
#[derive(Debug, Provider)]
#[provider(Source, id = "github", name = "Mock GitHub", config = MockForgeSettings, crate = crate::guatiao)]
struct MockForge {
    token_env: String,
    labels: Vec<String>,
    web: Option<String>,
}

#[derive(crate::guatiao::ToValue, crate::guatiao::FromValue, crate::guatiao::Schema)]
#[map(crate = crate::guatiao, deny_unknown_fields)]
struct MockForgeSettings {
    #[schema(format = "credential-variable:GH_TOKEN,JIRA_TOKEN,GITHUB_TOKEN")]
    #[map(default = "MOCK_FORGE_TOKEN".to_owned())]
    token_env: String,
    #[map(default)]
    repo: String,
    #[map(default)]
    site: String,
    #[map(default)]
    project: String,
    #[map(default)]
    labels: Vec<String>,
}

impl TryFrom<MockForgeSettings> for MockForge {
    type Error = ProviderError;

    fn try_from(settings: MockForgeSettings) -> Result<Self, Self::Error> {
        Ok(Self {
            token_env: settings.token_env,
            labels: settings.labels,
            web: (!settings.site.is_empty()).then_some(settings.site),
        })
    }
}

impl crate::Source for MockForge {
    fn poll(&self, _: crate::SourcePoll) -> Result<crate::SourceBatch, ProviderError> {
        Ok(crate::SourceBatch {
            items: Vec::new(),
            cursor: None,
            retry_after_secs: None,
        })
    }

    fn facts(&self) -> Result<crate::SourceFacts, ProviderError> {
        Ok(crate::SourceFacts {
            credential_variables: vec![
                self.token_env.clone(),
                "GH_TOKEN".to_owned(),
                "JIRA_TOKEN".to_owned(),
            ],
            intake_labels: self.labels.clone(),
            web: self.web.clone(),
            hosts: vec!["github.com".to_owned()],
            ..crate::SourceFacts::default()
        })
    }
}

/// A provider that keeps no history and works where the source is.
#[derive(Default, Provider)]
#[provider(SafeHouseProvider, id = "mock-plain", name = "Mock Plain", crate = crate::guatiao)]
pub(super) struct MockPlainProvider;

impl SafeHouseProvider for MockPlainProvider {
    fn open(&self, spec: &Value) -> Result<Object<dyn SafeHouseRun>, ProviderError> {
        let spec = SafeHouseSpec::from_value(spec)
            .map_err(|error| test_provider_error(&error.to_string()))?;
        Ok(MockSafeHouse {
            info: SafeHouseInfo {
                path: spec.source,
                branch: None,
                base: None,
                supports_history: false,
                isolated: false,
                detached: false,
                stale_base: None,
            },
        }
        .into_object())
    }
}

struct MockSafeHouse {
    info: SafeHouseInfo,
}

impl SafeHouseRun for MockSafeHouse {
    fn info(&self) -> Result<Value, ProviderError> {
        self.info
            .to_value()
            .map_err(|error| test_provider_error(&error.to_string()))
    }

    fn changes(&self) -> Result<Value, ProviderError> {
        ChangeLog::default()
            .to_value()
            .map_err(|error| test_provider_error(&error.to_string()))
    }

    fn finish(&self) -> Result<Value, ProviderError> {
        let _ = fs::remove_dir_all(&self.info.path);
        SafeHouseReport {
            path: self.info.path.clone(),
            branch: self.info.branch.clone(),
            base: self.info.base.clone(),
            kept: false,
            changes: Vec::new(),
        }
        .to_value()
        .map_err(|error| test_provider_error(&error.to_string()))
    }

    fn checkpoint(&self, spec: &Value) -> Result<Value, ProviderError> {
        let spec = crate::directorates::q::safehouse::CheckpointSpec::from_value(spec)
            .map_err(|error| test_provider_error(&error.to_string()))?;
        let branch = self.info.branch.clone().unwrap_or_default();
        SafeHouseCheckpoint {
            remote: spec.remote,
            commit: format!("checkpoint-of-{branch}"),
            branch,
            base: self.info.base.clone(),
        }
        .to_value()
        .map_err(|error| test_provider_error(&error.to_string()))
    }

    /// Unexported work is what `.mock-unexported` lists, one change a line; `.mock-dirty`
    /// stands for uncommitted changes.
    fn exports(&self) -> Result<Value, ProviderError> {
        let path = Path::new(&self.info.path);
        crate::directorates::q::safehouse::SafeHouseExports {
            unexported: fs::read_to_string(path.join(".mock-unexported"))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect(),
            dirty: path.join(".mock-dirty").exists(),
            ignored: fs::read_to_string(path.join(".mock-ignored"))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect(),
        }
        .to_value()
        .map_err(|error| test_provider_error(&error.to_string()))
    }

    fn discard(&self) -> Result<(), ProviderError> {
        if !self.info.isolated {
            return Err(test_provider_error("work in place is never removed"));
        }
        match fs::remove_dir_all(&self.info.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(test_provider_error(&error.to_string())),
        }
    }
}

crate::guatiao::local_providers!(
    id = "ai6-server-test-providers",
    version = "0.0.0",
    providers = [
        MockHandler,
        super::cable_reach_tests::MockCablesHandler,
        super::cable_wake_tests::MockWakeHandler,
        MockLimitedHandler,
        MockWindowHandler,
        MockWindowCompactHandler,
        super::accounts::testing::MockPooledHandler,
        MockSpendHandler,
        MockRecordingHandler,
        MockDripHandler,
        MockLinesHandler,
        MockDeniedHandler,
        MockTerminalProvider,
        MockSafeHouseProvider,
        MockPlainProvider,
        MockForge,
        super::stream_tests::MockStreamHandler,
        super::ephemeral::testing::MockMaker,
        super::vetting::testing::MockVerdictHandler,
        super::review::testing::MockAuthorHandler,
        super::review::testing::MockReviewerHandler,
        super::preflight::tests::MockDeciderHandler,
        super::placement_tests::MockProgramHandler,
        super::runner_refusal_tests::MockQuotingHandler,
        super::standing::testing::MockStandingHandler,
        super::charge_tests::MockChargeHandler,
        super::charge_tests::MockCompactingChargeHandler,
        super::charge_tests::MockClaudeShapedHandler,
        super::charge_tests::MockCodexShapedHandler,
        super::charge_tests::MockAskingHandler,
        super::charge_tests::MockDeskHandler,
        super::charge_tests::MockSteeringChargeHandler
    ]
);

fn test_provider_error(message: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_INTERNAL, message)
}

pub(super) fn test_plugins() -> plugins::Plugins {
    plugins_of(test_registry())
}

/// The mock providers every test Station has, to add a test's own to.
pub(super) fn test_registry() -> Registry {
    let mut registry = Registry::new("ai6-test", env!("CARGO_PKG_VERSION"));
    registry
        .register_local("ai6-server-test-providers", library)
        .expect("mock providers should register");
    registry
}

pub(super) fn plugins_of(registry: Registry) -> plugins::Plugins {
    plugins::Plugins::from_registry(registry)
        .stand_in("mock-dir", super::ephemeral::testing::mock_dir())
}

#[test]
fn a_key_the_providers_schema_does_not_know_is_refused_naming_the_provider_and_the_key() {
    let plugins = test_plugins();
    let named = |error: &str, provider: &str| {
        assert!(
            error.contains(&format!("{provider:?}")) && error.contains("\"bogus\""),
            "{error}"
        );
    };
    let handler = serde_json::json!({"allowed_tools": ["x"], "bogus": 1});
    let error = plugins
        .handler_from_settings(
            "mock-denied",
            &crate::provider_settings::ChosenSettings::from_serde(&handler).unwrap(),
        )
        .err()
        .unwrap();
    named(&error.to_string(), "mock-denied");
    let maker = crate::ChosenSettings::new()
        .with("root", "/tmp")
        .with("bogus", 1);
    let error = plugins
        .theater_provider_from_settings("mock-maker", &maker)
        .err()
        .unwrap();
    named(&error.to_string(), "mock-maker");
    let ok = crate::ChosenSettings::new().with("root", "/tmp");
    assert!(
        plugins
            .theater_provider_from_settings("mock-maker", &ok)
            .is_ok()
    );
}

pub(super) fn capacity_test_state(
    root: &Path,
    station_limit: usize,
    agent_limit: usize,
) -> DaemonState {
    test_state(
        root,
        &format!("max_concurrent = {station_limit}\n"),
        &format!("[agent.007]\nhandler = \"mock-agent\"\nmax_concurrent = {agent_limit}\n"),
    )
}

/// A state with Missions `mission-1` and `mission-2` queued for Agent 007 of Operation G.
pub(super) fn test_state(root: &Path, operation_settings: &str, agents: &str) -> DaemonState {
    let checkout = root.join("checkout");
    fs::create_dir_all(&checkout).unwrap();
    fs::write(
        root.join("operations.toml"),
        format!(
            "[operation.G]\npath = {:?}\n{operation_settings}",
            checkout.to_string_lossy()
        ),
    )
    .unwrap();
    fs::write(root.join("agents.toml"), agents).unwrap();
    let mut missions = MissionStore::default();
    for id in ["mission-1", "mission-2"] {
        missions
            .create(
                MissionId::try_new(id).unwrap(),
                Some("G".to_owned()),
                format!("work for {id}"),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
    }

    DaemonState {
        config: Default::default(),
        plugins: Arc::new(test_plugins()),
        roster: Arc::new(Roster::read_dir(root).unwrap()),
        intake: Arc::new(FileRegistry::open(root.join("registry"))),
        missions: Arc::new(Mutex::new(missions)),
        runs: Arc::new(Mutex::new(BTreeMap::new())),
        cables: no_op_cables(),
        station_id: "test".to_owned(),
        station: StationConfig::builder().terminal("mock-terminal").build(),
        transports: no_transports(),
        #[cfg(feature = "publisher")]
        publisher: None,
        starting: Arc::new(Mutex::new(BTreeSet::new())),
        max_concurrent_missions: 4,
        watchdog: WatchdogConfig::default(),
        retry_after: Arc::new(Mutex::new(BTreeMap::new())),
        startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
        events: Arc::new(Mutex::new(BTreeMap::new())),
        event_ready: Arc::new(Notify::new()),
        stopping: Arc::new(AtomicBool::new(false)),
        event_pumps: Arc::new(Mutex::new(Vec::new())),
        clock: Clock::system(),
        vetting: Default::default(),
        models: Default::default(),
        checkouts: Default::default(),
        usage_reads: Default::default(),
        failed_routes: Default::default(),
        capacity_seen: Default::default(),
        charges: Default::default(),
        hub: Default::default(),
        ledgers: Default::default(),
        fenced_noted: Default::default(),
        #[cfg(feature = "cables-mcp")]
        secret_runs: Default::default(),
    }
}

pub(super) async fn start_first_mission(state: &DaemonState) {
    let _ = start_mission(
        State(state.clone()),
        axum::extract::Path("mission-1".to_owned()),
        Json(StartMission {
            working_directory: None,
            initial_context: Vec::new(),
            environment: BTreeMap::new(),
        }),
    )
    .await
    .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
    wait_for_state(state, "mission-1", MissionState::Blocked).await;
}

pub(super) async fn wait_for_state(state: &DaemonState, mission_id: &str, wanted: MissionState) {
    let mut last = None;
    // Long enough for a machine busy with other builds; a passing test never waits this long.
    let reached = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            last = state
                .missions
                .lock()
                .unwrap()
                .get(mission_id)
                .map(|mission| (mission.state, mission.blocked_reason.clone()));
            if last.as_ref().is_some_and(|(seen, _)| *seen == wanted) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(
        reached.is_ok(),
        "Mission {mission_id} never reached {wanted:?}; it was last (state, reason) {last:?}"
    );
}

/// Waits for a Mission to be verifying, in the book and in its Run record, which is
/// written just after: a decision is taken on the record.
pub(super) async fn wait_for_verifying(state: &DaemonState, mission_id: &str) {
    wait_for_state(state, mission_id, MissionState::Verifying).await;
    let recorded = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let result = state
                .intake
                .latest_run(mission_id)
                .unwrap()
                .and_then(|record| record.result);
            if result.is_some_and(|result| result.state == MissionState::Verifying) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(
        recorded.is_ok(),
        "Mission {mission_id}'s record never said verifying"
    );
}

/// Waits for a Mission of an Operation to settle done: its Run ends and it goes verifying,
/// a person confirms it as the gateway would record, and the Station settles it.
pub(super) async fn wait_for_done(state: &DaemonState, mission_id: &str) {
    wait_for_verifying(state, mission_id).await;
    let operation = state
        .missions
        .lock()
        .unwrap()
        .get(mission_id)
        .and_then(|mission| mission.operation_id.clone())
        .expect("a verifying Mission has an Operation");
    let confirmed = crate::directorates::registry::runs::MissionVerdict::new(
        crate::directorates::registry::runs::OutcomeVerdict::Confirmed,
        "person-test",
        state.clock.now() as f64,
        Some("checked".to_owned()),
    );
    state
        .intake
        .record_verdict(&operation, mission_id, &confirmed)
        .unwrap();
    verdicts::settle_held(state);
    wait_for_state(state, mission_id, MissionState::Done).await;
}

/// A state whose clock stands at `start` and moves only when the test stores a new time.
pub(super) fn limited_state(
    root: &Path,
    operation_settings: &str,
    agents: &str,
    start: i64,
) -> (DaemonState, Arc<AtomicI64>) {
    let mut state = test_state(root, operation_settings, agents);
    let now = Arc::new(AtomicI64::new(start));
    let reading = now.clone();
    state.clock = Clock(Arc::new(move || reading.load(Ordering::SeqCst)));
    (state, now)
}

pub(super) async fn start_mission_one(state: &DaemonState) {
    let _ = start_mission(
        State(state.clone()),
        axum::extract::Path("mission-1".to_owned()),
        Json(StartMission {
            working_directory: None,
            initial_context: Vec::new(),
            environment: BTreeMap::new(),
        }),
    )
    .await
    .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
}

/// A Headquarters Station with no execution role of its own over `registry`, posting
/// Agent 007 with `handler` to Operation G.
pub(super) fn control_only_state(root: &Path, handler: &str) -> DaemonState {
    fs::write(
        root.join("operations.toml"),
        "[operation.G]\nworkspace = { source = \"/srv/g\" }\n",
    )
    .unwrap();
    fs::write(
        root.join("agents.toml"),
        format!("[agent.007]\nhandler = {handler:?}\n"),
    )
    .unwrap();
    DaemonState {
        config: Default::default(),
        plugins: Arc::new(test_plugins()),
        roster: Arc::new(Roster::read_dir(root).unwrap()),
        intake: Arc::new(FileRegistry::open(root.join("registry"))),
        missions: Arc::new(Mutex::new(MissionStore::default())),
        runs: Arc::new(Mutex::new(BTreeMap::new())),
        cables: no_op_cables(),
        station_id: "hq".to_owned(),
        station: StationConfig::builder()
            .roles([StationRole::Control])
            .build(),
        transports: no_transports(),
        #[cfg(feature = "publisher")]
        publisher: None,
        starting: Arc::new(Mutex::new(BTreeSet::new())),
        max_concurrent_missions: DEFAULT_MAX_CONCURRENT_MISSIONS,
        watchdog: WatchdogConfig::default(),
        retry_after: Arc::new(Mutex::new(BTreeMap::new())),
        startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
        events: Arc::new(Mutex::new(BTreeMap::new())),
        event_ready: Arc::new(Notify::new()),
        stopping: Arc::new(AtomicBool::new(false)),
        event_pumps: Arc::new(Mutex::new(Vec::new())),
        clock: Clock::system(),
        vetting: Default::default(),
        models: Default::default(),
        checkouts: Default::default(),
        usage_reads: Default::default(),
        failed_routes: Default::default(),
        capacity_seen: Default::default(),
        charges: Default::default(),
        hub: Default::default(),
        ledgers: Default::default(),
        fenced_noted: Default::default(),
        #[cfg(feature = "cables-mcp")]
        secret_runs: Default::default(),
    }
}

/// Checks `station` in as an execution Station running `running` of `capacity` Missions
/// with `handlers`.
pub(super) fn worker_check_in(
    state: &DaemonState,
    station: &str,
    (running, capacity): (usize, usize),
    handlers: &[&str],
) {
    state
        .intake
        .check_in(
            station,
            serde_json::from_value(serde_json::json!({
                "roles": ["execution"],
                "capacity": capacity,
                "running": running,
                "handlers": handlers,
                "theaters": [
                    crate::directorates::m::theaters::TheaterSummary::local()
                ]
            }))
            .unwrap(),
        )
        .unwrap();
}

pub(super) fn queue_brief(state: &DaemonState, id: &str, agent: Option<&str>) -> String {
    let mut brief = serde_json::json!({
        "title": format!("Work {id}"), "id": id, "source": "manual", "operation": "G"
    });
    if let Some(agent) = agent {
        brief["agent"] = serde_json::json!(agent);
    }
    let brief: Brief = serde_json::from_value(brief).unwrap();
    state.intake.submit_brief(&brief).unwrap();
    brief.key()
}

pub(super) fn require<T>(result: Result<T, ApiErrorResponse>, message: &str) -> T {
    match result {
        Ok(value) => value,
        Err(ApiErrorResponse(_, Json(body))) => panic!("{message}: {}", body.error),
    }
}

/// A Working Mission with a quiet mock Run registered under `gate`.
pub(super) fn quiet_run_state(
    mission_id: &str,
    gate: RunGate,
) -> (
    DaemonState,
    Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    mock_run_state(mission_id, gate, None, VecDeque::new())
}

pub(super) fn mock_run_state(
    mission_id: &str,
    gate: RunGate,
    trial: Option<crate::directorates::registry::trials::Trial>,
    events: VecDeque<AgentEvent>,
) -> (
    DaemonState,
    Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
) {
    let mission_id = MissionId::try_new(mission_id).unwrap();
    let run_id = RunId::try_new("provider-id-quiet").unwrap();
    let mut missions = MissionStore::default();
    missions
        .create_marked(
            mission_id.clone(),
            None,
            "keep working".to_owned(),
            Some("007".to_owned()),
            None,
            trial,
        )
        .unwrap();
    missions
        .transition(mission_id.as_str(), MissionState::Working)
        .unwrap();
    missions
        .attach_run(mission_id.as_str(), run_id.clone())
        .unwrap();
    let run = Arc::new(Mutex::new(
        MockRun {
            run_id: run_id.clone(),
            events: Mutex::new(events),
        }
        .into_object(),
    ));
    let state = DaemonState {
        config: Default::default(),
        plugins: Arc::new(test_plugins()),
        roster: Arc::new(Roster::default()),
        intake: Arc::new(FileRegistry::scratch()),
        missions: Arc::new(Mutex::new(missions)),
        runs: Arc::new(Mutex::new(BTreeMap::new())),
        cables: no_op_cables(),
        station_id: "test".to_owned(),
        station: StationConfig::builder().terminal("mock-terminal").build(),
        transports: no_transports(),
        #[cfg(feature = "publisher")]
        publisher: None,
        starting: Arc::new(Mutex::new(BTreeSet::new())),
        max_concurrent_missions: DEFAULT_MAX_CONCURRENT_MISSIONS,
        watchdog: WatchdogConfig::default(),
        retry_after: Arc::new(Mutex::new(BTreeMap::new())),
        startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
        events: Arc::new(Mutex::new(BTreeMap::new())),
        event_ready: Arc::new(Notify::new()),
        stopping: Arc::new(AtomicBool::new(false)),
        event_pumps: Arc::new(Mutex::new(Vec::new())),
        clock: Clock::system(),
        vetting: Default::default(),
        models: Default::default(),
        checkouts: Default::default(),
        usage_reads: Default::default(),
        failed_routes: Default::default(),
        capacity_seen: Default::default(),
        charges: Default::default(),
        hub: Default::default(),
        ledgers: Default::default(),
        fenced_noted: Default::default(),
        #[cfg(feature = "cables-mcp")]
        secret_runs: Default::default(),
    };
    state.runs.lock().unwrap().insert(
        mission_id.to_string(),
        AgentOperation {
            handler_provider: "mock-agent".to_owned(),
            terminal_provider: "mock-terminal".to_owned(),
            working_directory: ".".to_owned(),
            environment: BTreeMap::new(),
            model: None,
            effort: None,
            cover: None,
            safe_house: None,
            run: run.clone(),
            watchdog: Watchdog::default(),
            exposure: ExposureGate::default(),
            gate,
            run_id: Some(run_id),
            clearance: "field".to_owned(),
            resumed: false,
            cache: None,
            runner: None,
            reach: ReachWatch::default(),
            _web_proxy: None,
            #[cfg(feature = "cables-mcp")]
            cables_mcp: None,
            #[cfg(feature = "cables-mcp")]
            _theater_mcp: None,
            #[cfg(feature = "publisher")]
            telemetry: None,
        },
    );

    (state, run)
}

/// The kinds of the events a Mission has queued so far.
pub(super) fn queued_kinds(state: &DaemonState, mission: &str) -> Vec<String> {
    state
        .events
        .lock()
        .unwrap()
        .get(mission)
        .map(|queue| queue.iter().map(|event| event.kind.clone()).collect())
        .unwrap_or_default()
}

/// Waits until the Mission's ledger satisfies `ready`, and returns it.
pub(super) async fn wait_for_usage(
    state: &DaemonState,
    mission_id: &str,
    ready: impl Fn(&crate::MissionUsage) -> bool,
) -> crate::MissionUsage {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(Some(usage)) = state.intake.mission_usage(Some("G"), mission_id)
                && ready(&usage)
            {
                return usage;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("Mission {mission_id} never reached the expected usage"))
}

pub(super) async fn start_mission_by_id(state: &DaemonState, mission_id: &str) {
    let _ = start_mission(
        State(state.clone()),
        axum::extract::Path(mission_id.to_owned()),
        Json(StartMission {
            working_directory: None,
            initial_context: Vec::new(),
            environment: BTreeMap::new(),
        }),
    )
    .await
    .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
}

pub(super) fn exposure_sources(state: &DaemonState, mission_id: &str) -> Vec<String> {
    state
        .intake
        .mission_exposure(mission_id)
        .unwrap()
        .into_iter()
        .map(|exposure| exposure.source)
        .collect()
}

pub(super) fn mission_state(state: &DaemonState, mission_id: &str) -> Mission {
    state
        .missions
        .lock()
        .unwrap()
        .get(mission_id)
        .unwrap()
        .clone()
}

/// What the Station handed the recording handler, one entry per start or resume.
pub(super) static RECORDED_STARTS: Mutex<Vec<AgentStart>> = Mutex::new(Vec::new());

pub(super) static RECORDED_RESUMES: Mutex<Vec<AgentResume>> = Mutex::new(Vec::new());

/// Every message a mock Run was sent, with its provider ID.
pub(super) static RECORDED_MESSAGES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

#[derive(Default, Provider)]
#[provider(AgentHandler, id = "mock-recorder", name = "Mock Recorder", crate = crate::guatiao)]
struct MockRecordingHandler;

impl AgentHandler for MockRecordingHandler {
    fn start(
        &self,
        request: AgentStart,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        RECORDED_STARTS.lock().unwrap().push(request);
        Ok(MockRun::new(
            RunId::try_new("provider-id-remote")
                .map_err(|error| test_provider_error(&error.to_string()))?,
            "blocked",
        )
        .into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let run_id = request.run_id.clone();
        RECORDED_RESUMES.lock().unwrap().push(request);
        Ok(MockRun::new(run_id, "blocked").into_object())
    }
}

impl AgentHandlerOffers for MockRecordingHandler {}

/// A Station whose Operation `G` is bound to the Theater `phone`, which only a fake
/// transport reaches, plus one queued Mission with a unique ID.
pub(super) fn remote_hands_state(
    root: &Path,
    theater_root: &Path,
    theater: Theater,
) -> (DaemonState, String) {
    let state = test_state(root, "", "[agent.007]\nhandler = \"mock-recorder\"\n");
    fs::write(
        root.join("operations.toml"),
        "[operation.G]\ntheater = \"phone\"\n",
    )
    .unwrap();
    let mission_id = format!("remote-hands-{}", std::process::id());
    state
        .missions
        .lock()
        .unwrap()
        .create(
            MissionId::try_new(&mission_id).unwrap(),
            Some("G".to_owned()),
            "edit the file on the phone".to_owned(),
            Some("007".to_owned()),
            None,
        )
        .unwrap();
    let mut theaters = Theaters::default();
    theaters.insert(theater.clone()).unwrap();
    let transports = Transports::build(&theaters, &plugins::Plugins::scan(&[])).transport(
        theater,
        Box::new(
            crate::station::transports::testing::DirTransport::new(theater_root)
                .memory_environment(),
        ),
    );
    let mut state = state;
    state.roster = Arc::new(Roster::read_dir(root).unwrap());
    state.transports = Arc::new(transports);
    (state, mission_id)
}

pub(super) fn phone() -> Theater {
    Theater::new(
        "phone",
        TheaterAccess::Transport(crate::TransportAccess::new("dir")),
    )
    .workdir("/work")
}

#[cfg(feature = "cables-mcp")]
pub(super) async fn call_theater_tool(
    environment: &BTreeMap<String, String>,
    tool: &'static str,
    arguments: serde_json::Value,
) -> (bool, String) {
    use rmcp::ServiceExt;
    use rmcp::model::{CallToolRequestParams, ContentBlock};
    use rmcp::transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    };
    let transport = StreamableHttpClientTransport::with_client(
        crate::http::mcp_client(),
        StreamableHttpClientTransportConfig::with_uri(environment["AI6_THEATER_MCP_URL"].clone())
            .auth_header(environment["AI6_THEATER_MCP_TOKEN"].clone()),
    );
    let client = ().serve(transport).await.unwrap();
    let response = client
        .call_tool(
            CallToolRequestParams::new(tool)
                .with_arguments(serde_json::from_value(arguments).unwrap()),
        )
        .await
        .unwrap();
    client.cancel().await.unwrap();
    let [ContentBlock::Text(text)] = response.content.as_slice() else {
        panic!("a tool answers one text block");
    };
    (response.is_error == Some(true), text.text.clone())
}

/// Every regular file under `root` whose bytes contain `needle`. A FIFO is skipped: opening
/// one to read waits for a writer.
pub(super) fn files_holding(root: &Path, needle: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file()
                && fs::read(&path).is_ok_and(|bytes| {
                    bytes
                        .windows(needle.len())
                        .any(|window| window == needle.as_bytes())
                })
            {
                found.push(path);
            }
        }
    }
    found
}

pub(super) fn credential_loadouts() -> crate::directorates::q::LoadoutCatalog {
    credential_loadouts_from("fake-secrets")
}

/// As [`credential_loadouts`], with the secrets of `provider`.
pub(super) fn credential_loadouts_from(provider: &str) -> crate::directorates::q::LoadoutCatalog {
    crate::directorates::q::LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, "[loadout.007]\nsecrets = [\"forge-token\", \"release-token\"]\n\n\
         [secret.release-token]\nenv = \"RELEASE_TOKEN\"\ngreen_ink = true\nkinds = [\"release\"]\n")
        .unwrap()
        .into_builder().default_secret_provider(provider).build()
}

/// Ticks the drip harness emits before it completes, one every [`DRIP_INTERVAL`].
pub(super) const DRIP_TICKS: u32 = 60;

pub(super) const DRIP_INTERVAL: Duration = Duration::from_millis(50);

/// The highest tick a drip harness may say, by the `AI6_DRIP_HOLD` value it was started with;
/// one started without it says them all. A test raises it as it needs the harness to have got
/// further, so how far it has got never depends on how fast the machine runs.
pub(super) static DRIP_HOLDS: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());

/// A harness that says `tick N` for N in 1 through [`DRIP_TICKS`] at a steady pace and
/// then completes, whoever is listening. Started with `AI6_DRIP_SAYS`, the name of a variable, it
/// says that one's value after each tick.
#[derive(Default, Provider)]
#[provider(AgentHandler, id = "mock-drip", name = "Mock Drip", crate = crate::guatiao)]
struct MockDripHandler;

impl AgentHandler for MockDripHandler {
    fn start(
        &self,
        request: AgentStart,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let hold = request.environment.get("AI6_DRIP_HOLD").cloned();
        let says = request
            .environment
            .get("AI6_DRIP_SAYS")
            .and_then(|name| request.environment.get(name))
            .cloned();
        RECORDED_STARTS.lock().unwrap().push(request);
        // Each start is a new Run, so a later run can be told apart.
        static STARTS: AtomicUsize = AtomicUsize::new(0);
        let start = STARTS.fetch_add(1, Ordering::Relaxed);
        Ok(DripRun::new(
            RunId::try_new(format!("provider-id-drip-{start}"))
                .map_err(|error| test_provider_error(&error.to_string()))?,
            hold,
            says,
        )
        .into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Ok(DripRun::new(request.run_id, None, None).into_object())
    }
}

impl AgentHandlerOffers for MockDripHandler {}

struct DripRun {
    run_id: RunId,
    next: Mutex<(u32, std::time::Instant)>,
    hold: Option<String>,
    says: Option<String>,
}

impl DripRun {
    fn new(run_id: RunId, hold: Option<String>, says: Option<String>) -> Self {
        Self {
            run_id,
            hold,
            says,
            next: Mutex::new((1, std::time::Instant::now() + DRIP_INTERVAL)),
        }
    }
}

impl AgentSession for DripRun {
    fn session_id(&self) -> Result<Option<String>, ProviderError> {
        Ok(Some(self.run_id.to_string()))
    }

    fn send_message(&self, _message: AgentMessage) -> Result<(), ProviderError> {
        Ok(())
    }

    fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
        let mut next = self.next.lock().unwrap();
        let (tick, due) = *next;
        if tick > DRIP_TICKS + 1 {
            drop(next);
            std::thread::sleep(Duration::from_millis(10));
            return Ok(None);
        }
        let held = self.hold.as_ref().is_some_and(|hold| {
            tick > DRIP_HOLDS
                .lock()
                .unwrap()
                .get(hold)
                .copied()
                .unwrap_or(u32::MAX)
        });
        if held {
            drop(next);
            std::thread::sleep(Duration::from_millis((timeout_ms as u64).min(10)));
            return Ok(None);
        }
        let wait = due.saturating_duration_since(std::time::Instant::now());
        if wait > Duration::from_millis(timeout_ms as u64) {
            drop(next);
            std::thread::sleep(Duration::from_millis(timeout_ms as u64));
            return Ok(None);
        }
        std::thread::sleep(wait);
        *next = (tick + 1, due + DRIP_INTERVAL);
        let (kind, text) = if tick > DRIP_TICKS {
            ("completed", "all ticks said".to_owned())
        } else {
            let said = match &self.says {
                Some(says) => format!("tick {tick} {says}\n"),
                None => format!("tick {tick}"),
            };
            ("text", said)
        };
        Ok(Some(AgentEvent {
            kind: kind.to_owned(),
            text: Some(text),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        }))
    }

    fn interrupt(&self) -> Result<(), ProviderError> {
        Ok(())
    }

    fn close(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

/// Serves a runner with the mock providers until the returned sender is dropped.
pub(super) async fn start_test_runner(state_dir: &Path) -> tokio::sync::oneshot::Sender<()> {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let config = crate::station::runner::RunnerConfig::new(state_dir);
    tokio::spawn(crate::station::runner::serve_with_plugins(
        config,
        Arc::new(test_plugins()),
        async move {
            let _ = stopped.await;
        },
    ));
    for _ in 0..500 {
        if crate::station::runner::RunnerInfo::read(state_dir).is_ok() {
            return stop;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the runner did not start");
}

/// A Station whose own host runs a runner, with Mission `mission-1` queued for the drip
/// harness and its Mission book on disk, as a restarted Station finds it.
pub(super) fn runner_station(root: &Path, runner_dir: &Path) -> DaemonState {
    runner_station_of(root, runner_dir, "[agent.007]\nhandler = \"mock-drip\"\n")
}

/// [`runner_station`] with the Agents of `agents`.
pub(super) fn runner_station_of(root: &Path, runner_dir: &Path, agents: &str) -> DaemonState {
    let mut state = test_state(root, "", agents);
    let book = root.join("missions.json");
    let mut missions = MissionStore::open(&book).unwrap();
    if missions.get("mission-1").is_none() {
        missions
            .create(
                MissionId::try_new("mission-1").unwrap(),
                Some("G".to_owned()),
                "say every tick".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
    }
    let recovered = recover_startup_missions(&mut missions).unwrap();
    state.missions = Arc::new(Mutex::new(missions));
    state.startup_recovery = Arc::new(Mutex::new(recovered));
    let mut theaters = Theaters::default();
    theaters
        .insert(
            Theater::new(LOCAL_THEATER, TheaterAccess::Local).runner(
                crate::RunnerSettings::default()
                    .state_dir(runner_dir.to_string_lossy().into_owned())
                    // The test's own runner serves; never start this test binary as one.
                    .command(root.join("no-runner-command").to_string_lossy()),
            ),
        )
        .unwrap();
    state.transports = Arc::new(Transports::build(&theaters, &plugins::Plugins::scan(&[])));
    state
}

/// The tick numbers among `events`, and whether the Run completed.
pub(super) fn ticks(events: &[AgentEvent]) -> (Vec<u32>, bool) {
    let ticks = events
        .iter()
        .filter_map(|event| {
            let said = event.text.as_deref()?.strip_prefix("tick ")?;
            said.split_whitespace().next()?.parse().ok()
        })
        .collect();
    (ticks, events.iter().any(|event| event.kind == "completed"))
}

/// A harness that is a real process: `sh` printing `tick N` lines, read through the
/// terminal the Station hands the handler. End of output completes the Run.
#[derive(Default, Provider)]
#[provider(AgentHandler, id = "mock-lines", name = "Mock Lines", crate = crate::guatiao)]
struct MockLinesHandler;

impl AgentHandler for MockLinesHandler {
    fn start(
        &self,
        request: AgentStart,
        terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let script = request
            .environment
            .get("MOCK_LINES_SCRIPT")
            .cloned()
            .unwrap_or_else(|| {
                "i=1; while [ $i -le 40 ]; do echo \"tick $i\"; i=$((i + 1)); sleep 0.05; done"
                    .to_owned()
            });
        let spec = crate::directorates::q::terminal::Spec {
            argv: vec!["sh".to_owned(), "-c".to_owned(), script],
            cwd: Some(request.working_directory),
            env: Some(request.environment),
            rows: 24,
            cols: 80,
        };
        let terminal = terminal.spawn(
            &spec
                .to_value()
                .map_err(|error| test_provider_error(&error.to_string()))?,
        )?;
        Ok(LineRun {
            terminal,
            pending: Mutex::new(Vec::new()),
            done: AtomicBool::new(false),
        }
        .into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Ok(MockRun::new(request.run_id, "completed").into_object())
    }
}

impl AgentHandlerOffers for MockLinesHandler {}

struct LineRun {
    terminal: Object<dyn TerminalRun>,
    pending: Mutex<Vec<u8>>,
    done: AtomicBool,
}

impl AgentSession for LineRun {
    fn session_id(&self) -> Result<Option<String>, ProviderError> {
        Ok(Some("provider-id-lines".to_owned()))
    }

    fn send_message(&self, _message: AgentMessage) -> Result<(), ProviderError> {
        Ok(())
    }

    fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
        let event = |kind: &str, text: String| AgentEvent {
            kind: kind.to_owned(),
            text: Some(text),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        };
        loop {
            let mut pending = self.pending.lock().unwrap();
            if let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                let text = String::from_utf8_lossy(&line).trim().to_owned();
                return Ok(Some(event("text", text)));
            }
            drop(pending);
            if self.done.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(10));
                return Ok(None);
            }
            let mut buffer = [0u8; 4096];
            match self.terminal.read(&mut buffer, timeout_ms)? {
                crate::directorates::q::terminal::READ_TIMED_OUT => return Ok(None),
                0 => {
                    self.done.store(true, Ordering::Release);
                    return Ok(Some(event("completed", "output ended".to_owned())));
                }
                count => self
                    .pending
                    .lock()
                    .unwrap()
                    .extend_from_slice(&buffer[..count as usize]),
            }
        }
    }

    fn interrupt(&self) -> Result<(), ProviderError> {
        Ok(())
    }

    fn close(&self) -> Result<(), ProviderError> {
        self.terminal.kill()
    }
}

/// A Station whose Operation `G` is bound to the Theater `box`, a POSIX host reached
/// through a link the test can drop, with Mission `mission-1` queued for `handler`.
#[cfg(unix)]
pub(super) fn shell_station(
    root: &Path,
    theater: Theater,
    handler: &str,
    runner_dir: Option<&Path>,
) -> (DaemonState, Arc<AtomicBool>, Arc<AtomicUsize>) {
    let mut state = test_state(root, "", &format!("[agent.007]\nhandler = \"{handler}\"\n"));
    fs::write(
        root.join("operations.toml"),
        "[operation.G]\ntheater = \"box\"\n",
    )
    .unwrap();
    state.roster = Arc::new(Roster::read_dir(root).unwrap());
    let home = root.join("home");
    fs::create_dir_all(&home).unwrap();
    let shell = crate::station::transports::testing::ShellTransport::new(&home, runner_dir);
    let (link, forwards) = (shell.link(), shell.forwards());
    let mut theaters = Theaters::default();
    theaters.insert(theater.clone()).unwrap();
    state.transports = Arc::new(
        Transports::build(&theaters, &plugins::Plugins::scan(&[]))
            .transport(theater, Box::new(shell)),
    );
    (state, link, forwards)
}

/// Collects the Mission's events until it completes, dropping the link for a while once
/// `drop_after` ticks have arrived.
#[cfg(unix)]
pub(super) async fn ticks_across_a_dropped_link(
    state: &DaemonState,
    link: &AtomicBool,
    drop_after: usize,
    outage: Duration,
) -> (Vec<u32>, bool) {
    let mut events = Vec::new();
    let mut dropped = false;
    tokio::time::timeout(Duration::from_secs(30), async {
        while !ticks(&events).1 {
            if !dropped && ticks(&events).0.len() >= drop_after {
                dropped = true;
                link.store(true, Ordering::Release);
                tokio::time::sleep(outage).await;
                link.store(false, Ordering::Release);
            }
            if let Some(event) = pop_event(state, "mission-1") {
                events.push(event);
            } else {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the Run did not complete: {:?}", ticks(&events).0));
    ticks(&events)
}
