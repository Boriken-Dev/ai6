//! The Station's harness: how a run's handler is started, resumed and given its scripts, tools and skills.

use super::*;

/// A running harness: its Run, flags, token expiry, what it started under
/// ([`Desk::started_under`]), and its workspace.
pub(super) type Running = (SharedRun, Arc<Flags>, f64, String, Option<SharedWorkspace>);

/// The settings a handler starts with: its route's, or its Agent's.
pub(super) type HandlerSettings = crate::provider_settings::ChosenSettings;

/// Starts and resumes harnesses: the Station's own handlers and terminal, or a test's.
pub(in super::super) trait Harness: Send + Sync {
    /// Whether `handler` can be started here.
    fn available(&self, handler: &str) -> bool;
    /// Starts a harness with `handler` and its `settings`.
    fn start(
        &self,
        handler: &str,
        settings: &HandlerSettings,
        request: AgentStart,
    ) -> Result<Object<dyn AgentSession>, String>;
    /// Resumes a Run with `handler` and its `settings`.
    fn resume(
        &self,
        handler: &str,
        settings: &HandlerSettings,
        request: AgentResume,
    ) -> Result<Object<dyn AgentSession>, String>;
    /// Why `handler`'s harness, started with `environment`, cannot run scripts in its own
    /// sandbox here; `None` when it can.
    fn scripts(&self, handler: &str, environment: &BTreeMap<String, String>) -> Option<String> {
        let _ = (handler, environment);
        Some("this Station's harness runs no scripts".to_owned())
    }
    /// Why `handler`'s harness cannot load exactly an assistant's skills; `None` when it can.
    fn skills(&self, handler: &str) -> Option<String> {
        let _ = handler;
        None
    }
    /// Why `handler`'s harness cannot be kept to AI6's MCP servers and a network no wider than
    /// the reach; `None` when it can.
    fn network(&self, handler: &str) -> Option<String> {
        let _ = handler;
        None
    }
    /// Why `handler`, started with `settings`, is not held to the tools an assistant is given by
    /// its own settings; `None` when it is, or chooses them itself.
    fn tool_limit(&self, handler: &str, settings: &HandlerSettings) -> Option<String> {
        let _ = (handler, settings);
        None
    }
    /// Why `handler`'s harness cannot be shown images; `None` when it reads a message in the
    /// content form.
    fn images(&self, handler: &str) -> Option<String> {
        let _ = handler;
        Some("this Station's harness takes no image".to_owned())
    }
    /// What `handler` declares it carries out on a live session; nothing by default.
    fn session_commands(&self, handler: &str) -> crate::SessionCommands {
        let _ = handler;
        crate::SessionCommands::none()
    }
    /// Where `handler`'s harness keeps its record of the Run `query` names, if it says.
    fn record(
        &self,
        handler: &str,
        settings: &HandlerSettings,
        query: RunRecordQuery,
    ) -> Option<RunRecordFile> {
        let _ = (handler, settings, query);
        None
    }
}

/// The Station's handlers, each on the terminal provider the Station chooses for it.
pub(super) struct StationHarness(pub(super) DaemonState);

/// A handler, the terminal its harness is to start in, and that terminal's provider.
type Launch = (
    Box<dyn AgentHandler>,
    Object<dyn crate::directorates::q::terminal::AgentTerminal>,
    String,
);

/// Logs which handler and terminal provider an assistant harness got; `run` is the
/// `assistant--<conversation digest>` its Run is started under.
fn log_start(run: &MissionId, how: &str, handler: &str, terminal: &str) {
    let conversation = run.as_str().trim_start_matches("assistant--");
    super::super::log_harness_start(
        &format!("assistant conversation {conversation}"),
        how,
        handler,
        terminal,
    );
}

impl StationHarness {
    /// `handler` with `settings`, and a terminal that suits what it declares.
    fn handler(&self, handler: &str, settings: &HandlerSettings) -> Result<Launch, String> {
        let handler = self
            .0
            .plugins
            .handler_from_settings(handler, settings)
            .map_err(|error| error.to_string())?;
        let stdio = handler.stdio().map_err(|error| error.to_string())?;
        let provider = station_terminal(&self.0, stdio)?;
        let terminal = self
            .0
            .plugins
            .terminal(&provider, None)
            .map_err(|error| error.to_string())?;
        Ok((handler, TerminalBridge::agent_terminal(terminal), provider))
    }
}

impl Harness for StationHarness {
    fn available(&self, handler: &str) -> bool {
        super::super::available_handlers(&self.0)
            .iter()
            .any(|id| id == handler)
    }

    fn start(
        &self,
        handler: &str,
        settings: &HandlerSettings,
        request: AgentStart,
    ) -> Result<Object<dyn AgentSession>, String> {
        let (launch, terminal, provider) = self.handler(handler, settings)?;
        let run = request.mission_id.clone();
        let started = crate::station::acp::start(launch, terminal, request)
            .map_err(|error| error.to_string())?;
        log_start(&run, "started", handler, &provider);
        Ok(started)
    }

    fn resume(
        &self,
        handler: &str,
        settings: &HandlerSettings,
        request: AgentResume,
    ) -> Result<Object<dyn AgentSession>, String> {
        let (launch, terminal, provider) = self.handler(handler, settings)?;
        let run = request.mission_id.clone();
        let resumed = crate::station::acp::resume(launch, terminal, request)
            .map_err(|error| error.to_string())?;
        log_start(&run, "resumed", handler, &provider);
        Ok(resumed)
    }

    fn scripts(&self, handler: &str, environment: &BTreeMap<String, String>) -> Option<String> {
        let handler = match self.0.plugins.handler(handler, None) {
            Ok(handler) => handler,
            Err(error) => return Some(error.to_string()),
        };
        handler
            .assistant_scripts(environment.clone())
            .unwrap_or_else(|error| Some(error.to_string()))
    }

    fn network(&self, handler: &str) -> Option<String> {
        match self.0.plugins.handler(handler, None) {
            Ok(handler) => handler
                .assistant_network()
                .unwrap_or_else(|error| Some(error.to_string())),
            Err(error) => Some(error.to_string()),
        }
    }

    fn tool_limit(&self, handler: &str, settings: &HandlerSettings) -> Option<String> {
        let handler = self
            .0
            .plugins
            .handler_from_settings(handler, settings)
            .ok()?;
        handler
            .assistant_tool_limit()
            .unwrap_or_else(|error| Some(error.to_string()))
    }

    fn skills(&self, handler: &str) -> Option<String> {
        match self.0.plugins.handler(handler, None) {
            Ok(handler) => handler
                .assistant_skills()
                .unwrap_or_else(|error| Some(error.to_string())),
            Err(error) => Some(error.to_string()),
        }
    }

    fn record(
        &self,
        handler: &str,
        settings: &HandlerSettings,
        query: RunRecordQuery,
    ) -> Option<RunRecordFile> {
        let handler = self
            .0
            .plugins
            .handler_from_settings(handler, settings)
            .ok()?;
        handler.run_record(query).ok().flatten()
    }

    fn session_commands(&self, handler: &str) -> crate::SessionCommands {
        super::super::compaction::declared(&self.0, handler, None)
    }

    fn images(&self, handler: &str) -> Option<String> {
        match self.0.plugins.handler(handler, None) {
            Ok(handler) => handler
                .image_input()
                .unwrap_or_else(|error| Some(error.to_string())),
            Err(error) => Some(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::path::Path;
    use super::super::super::tests::test_state;
    use super::super::*;
    use crate::directorates::registry::contexts::{
        ContextSource, EVENTS_FORMAT as CONTEXT_EVENTS_FORMAT,
    };
    use crate::directorates::section_00::assistant::{
        AssistantChange, AssistantCommit, AssistantWorkspace,
    };
    use crate::guatiao::library::ProviderError;
    use crate::{CLEARED_EVENT, COMPACTED_EVENT, SessionChange, SessionCommand};
    use crate::directorates::section_00::agent::RunNetwork as NetOf;

    #[tokio::test]
    async fn a_harness_record_is_filed_as_the_conversation_s_context_after_each_turn() {
        let fixture = fixture(true, IDLE);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("provider-assistant-1.jsonl");
        std::fs::write(&path, "{\"type\":\"user\"}\n{\"type\":\"assistant\"}\n").unwrap();
        *fixture.record.lock().unwrap() = Some(RunRecordFile {
            path: path.to_string_lossy().into_owned(),
            format: "claude-code-jsonl".to_owned(),
        });
        fixture
            .desk
            .handle(job("c-ctx", "Which Stations are busy?"))
            .await;
        until(|| kinds(&fixture, "c-ctx").contains(&AssistantEventKind::Completed)).await;
        let registry = fixture.desk.state.intake.clone();
        let context = registry
            .run_context("provider-assistant-1")
            .unwrap()
            .expect("filed at the turn's end");
        assert_eq!(context.conversation(), Some("c-ctx"));
        assert_eq!(context.source, ContextSource::Harness);
        assert_eq!(context.format, "claude-code-jsonl");
        assert_eq!(context.handler, "mock-assistant");
        assert!(context.content.contains("\"assistant\""));
        assert_eq!(context.cut_from, None);
        let asked = fixture.asked.lock().unwrap().records[0].clone();
        assert_eq!(asked.run_id, "provider-assistant-1");
        assert!(asked.environment.contains_key("CLAUDE_CONFIG_DIR"));

        // A record past the cap keeps its newest lines and says how large it was.
        let cap = registry.limits().contexts.context_bytes.or_max();
        let line = format!("{{\"pad\":\"{}\"}}\n", "x".repeat(1_000));
        let mut long = line.repeat(cap / line.len() + 2);
        long.push_str("{\"type\":\"last\"}\n");
        std::fs::write(&path, &long).unwrap();
        fixture.desk.handle(job("c-ctx", "And now?")).await;
        until(|| {
            registry
                .run_context("provider-assistant-1")
                .unwrap()
                .is_some_and(|context| context.cut_from.is_some())
        })
        .await;
        let cut = registry
            .run_context("provider-assistant-1")
            .unwrap()
            .unwrap();
        assert_eq!(cut.cut_from, Some(long.len() as u64));
        assert!(cut.content.len() <= cap);
        assert!(cut.content.ends_with("{\"type\":\"last\"}\n"));
        assert!(cut.content.starts_with("{\"pad\""), "from a line start");
    }

    #[test]
    fn a_resumed_harness_gets_its_agents_handler_settings() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "",
            "[agent.moneypenny]\nhandler = \"mock-denied\"\n\
             [agent.moneypenny.handler_settings]\ncommand = \"the-agent\"\n",
        );
        let settings = state
            .roster
            .agent(None, "moneypenny")
            .unwrap()
            .handler_settings;
        let run = StationHarness(state)
            .resume(
                "mock-denied",
                &settings,
                AgentResume {
                    mission_id: MissionId::try_new("assistant--a").unwrap(),
                    run_id: RunId::try_new("provider-id").unwrap(),
                    message: None,
                    working_directory: root.path().to_string_lossy().into_owned(),
                    clearance: "desk".to_owned(),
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
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        let told = loop {
            assert!(Instant::now() < deadline, "the handler said nothing");
            if let Some(event) = run.next_event(100).unwrap() {
                break event;
            }
        };
        assert_eq!(told.kind, "notice");
        assert!(told.text.unwrap().contains("the-agent"));
    }
}
