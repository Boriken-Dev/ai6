//! What a run is offered by the Station: tools and cables, and what it does when they are unreachable.

use super::*;

/// Tells whether the Station runs elevated: [`crate::station::elevation::is_elevated`], or a
/// test's.
pub(super) type ElevationProbe = Arc<dyn Fn() -> std::io::Result<bool> + Send + Sync>;

/// Writes one line to the Station's log, `ai6: ` added.
pub(super) type Logger = Arc<dyn Fn(&str) + Send + Sync>;

/// A conversation's workspace, shared by the desk (a turn starts, a commit arrives) and its
/// pump (a turn ends, the harness closes).
pub(super) type SharedWorkspace = Arc<Mutex<Workspace>>;

/// What the desk asks of Universal Exports while a conversation's harness runs.
pub(in super::super) trait Exports: Send + Sync {
    /// Whether the person of `conversation` holds `cable.send` and `cable.read` on `operation`
    /// now, asked before every Cable call.
    #[cfg(feature = "cables-mcp")]
    fn standing(&self, conversation: &str, operation: &str) -> Result<Standing, String>;
    /// Uploads one file of the page `publish_page` is publishing for `conversation`, the call
    /// being named by `digest` ([`page_call_digest`]).
    fn upload_page_file(
        &self,
        _conversation: &str,
        _digest: &str,
        _path: &str,
        _bytes: Vec<u8>,
    ) -> Result<(), String> {
        Err("no Universal Exports to upload to".to_owned())
    }
    /// Ends that upload with the manifest of what was sent, or the reason nothing was.
    fn finish_page(
        &self,
        _conversation: &str,
        _digest: &str,
        _manifest: Result<Vec<AssistantPageFile>, String>,
    ) -> Result<(), String> {
        Err("no Universal Exports to upload to".to_owned())
    }
    /// The bytes of the image named `sha256` that the person of `conversation` sent, at most
    /// `most` of them.
    fn image(&self, _conversation: &str, _sha256: &str, _most: u64) -> Result<Vec<u8>, String> {
        Err("no Universal Exports to read the image from".to_owned())
    }
}

/// The tools a conversation's harness is started with: her profile and the attention summary.
/// A harness that is not given them cannot tell whom it answers or what needs them.
pub(super) const REQUIRED_TOOLS: [&str; 2] = ["profile", "attention"];

/// Why her tool endpoint cannot be used by a harness, as the cause the person is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum ToolsFault {
    /// The endpoint did not answer or answered nothing usable.
    Transport(String),
    /// The endpoint refused the conversation's token.
    Authorization(String),
    /// The endpoint answered and does not list these tools, comma-separated.
    Missing(String),
}

impl ToolsFault {
    /// The refusal text: `tools-unavailable (CAUSE): DETAIL`.
    pub(super) fn reason(&self) -> String {
        let (cause, detail) = match self {
            Self::Transport(detail) => ("transport", detail.clone()),
            Self::Authorization(detail) => ("authorization", detail.clone()),
            Self::Missing(names) => ("missing tools", format!("the endpoint lists no {names}")),
        };
        format!("{TOOLS_UNAVAILABLE} ({cause}): {detail}")
    }
}

/// How a refusal for her tools begins.
pub(in super::super) const TOOLS_UNAVAILABLE: &str = "tools-unavailable";

/// Lists the tools her endpoint serves to a token.
pub(in super::super) trait ToolLister: Send + Sync {
    /// The names of the tools `url` lists for `token`.
    fn list(&self, url: &str, token: &str) -> Result<Vec<String>, ToolsFault>;
}

/// No Universal Exports to ask: every answer is an error, which refuses the Cable call.
pub(super) struct Unreachable;

impl Exports for Unreachable {
    #[cfg(feature = "cables-mcp")]
    fn standing(&self, _conversation: &str, _operation: &str) -> Result<Standing, String> {
        Err("no Universal Exports to ask".to_owned())
    }
}

/// A conversation's Cable endpoint's view of [`Exports`]: no answer refuses the call.
#[cfg(feature = "cables-mcp")]
pub(super) struct ExportsGate(pub(super) Arc<dyn Exports>);

#[cfg(feature = "cables-mcp")]
impl CableGate for ExportsGate {
    fn standing(&self, conversation: &str, operation: &str) -> Option<Standing> {
        self.0.standing(conversation, operation).ok()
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

    /// A tool listing that answers `answer` and keeps what it was asked.
    struct Lists {
        answer: Result<Vec<String>, ToolsFault>,
        asked: Mutex<Vec<(String, String)>>,
    }

    impl Lists {
        fn new(answer: Result<Vec<String>, ToolsFault>) -> Arc<Self> {
            Arc::new(Self {
                answer,
                asked: Mutex::default(),
            })
        }
    }

    impl ToolLister for Lists {
        fn list(&self, url: &str, token: &str) -> Result<Vec<String>, ToolsFault> {
            self.asked
                .lock()
                .unwrap()
                .push((url.to_owned(), token.to_owned()));
            self.answer.clone()
        }
    }

    /// The text of the one report of `conversation` that is a rejection.
    fn rejection(fixture: &Fixture, conversation: &str) -> String {
        let reports = fixture.reports.lock().unwrap();
        reports
            .iter()
            .filter(|report| report.conversation_id == conversation)
            .flat_map(|report| report.events.iter())
            .find(|event| event.kind == AssistantEventKind::Rejected)
            .and_then(|event| event.text.clone())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn a_harness_that_cannot_reach_her_tools_ends_the_turn_naming_the_cause() {
        let cases = [
            (
                ToolsFault::Transport("connection refused".to_owned()),
                "tools-unavailable (transport)",
            ),
            (
                ToolsFault::Authorization("the endpoint answered 401".to_owned()),
                "tools-unavailable (authorization)",
            ),
        ];
        for (index, (fault, said)) in cases.into_iter().enumerate() {
            let mut fixture = fixture(false, IDLE);
            Arc::get_mut(&mut fixture.desk).unwrap().tools = Some(Lists::new(Err(fault)));
            let conversation = format!("c-tools-{index}");
            fixture.desk.handle(job(&conversation, "hello")).await;
            assert_eq!(
                kinds(&fixture, &conversation),
                [AssistantEventKind::Rejected]
            );
            let reason = rejection(&fixture, &conversation);
            assert!(reason.starts_with(said), "{reason}");
            let asked = fixture.asked.lock().unwrap();
            assert!(asked.starts.is_empty() && asked.resumes.is_empty());
        }
        let mut fixture = fixture(false, IDLE);
        let names = vec!["attention".to_owned(), "board".to_owned()];
        Arc::get_mut(&mut fixture.desk).unwrap().tools = Some(Lists::new(Ok(names)));
        fixture.desk.handle(job("c-short", "hello")).await;
        let reason = rejection(&fixture, "c-short");
        assert!(
            reason.starts_with("tools-unavailable (missing tools)") && reason.contains("profile"),
            "{reason}"
        );
        assert!(fixture.asked.lock().unwrap().starts.is_empty());
    }

    #[tokio::test]
    async fn her_tools_are_listed_at_the_station_records_address_before_a_harness_starts() {
        let mut fixture = fixture(false, IDLE);
        let lists = Lists::new(Ok(REQUIRED_TOOLS
            .iter()
            .map(|tool| (*tool).to_owned())
            .collect()));
        {
            let desk = Arc::get_mut(&mut fixture.desk).unwrap();
            desk.tools = Some(lists.clone());
            desk.state.station.assistant_tools_url = Some("https://tools.example/".to_owned());
        }
        let mut started = job("c-url", "hello");
        started.mcp_token = "token-of-c-url-".repeat(3);
        fixture.desk.handle(started).await;
        until(|| kinds(&fixture, "c-url").contains(&AssistantEventKind::Completed)).await;
        let asked = lists.asked.lock().unwrap();
        assert_eq!(
            *asked,
            [(
                "https://tools.example/v1/moneypenny/mcp".to_owned(),
                "token-of-c-url-".repeat(3)
            )]
        );
        let started = fixture.asked.lock().unwrap();
        assert_eq!(
            started.starts[0].environment[ASSISTANT_MCP_URL_ENV],
            "https://tools.example/v1/moneypenny/mcp"
        );
    }
}
