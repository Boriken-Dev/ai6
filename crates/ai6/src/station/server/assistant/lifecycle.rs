//! A Desk's runs: the ones it knows, interrupting and closing them.

use super::*;

impl Desk {
    pub(super) fn running(&self, conversation: &str) -> Option<Running> {
        let live = self.live.lock().ok()?;
        let entry = live.get(conversation)?;
        entry.flags.alive.load(Ordering::Acquire).then(|| {
            (
                entry.run.clone(),
                entry.flags.clone(),
                entry.token_expires_at,
                entry.started.clone(),
                entry.workspace.clone(),
            )
        })
    }

    /// Installs the skills `job` gives her in `area` ([`skills::install`]).
    pub(super) async fn install_skills(
        &self,
        job: &AssistantJob,
        area: &str,
    ) -> Result<skills::Installed, String> {
        if job.skills.is_empty() {
            return Ok(skills::Installed::default());
        }
        let (state, log, area, wanted) = (
            self.state.clone(),
            self.log.clone(),
            PathBuf::from(area),
            job.skills.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let current = state.current();
            skills::install(&state, &log, &area, current.roster.assistant(), &wanted)
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|reason| format!("the assistant's skills could not be installed: {reason}"))
    }

    /// The mode a job's harness starts in, and its workspace with the notices preparing it
    /// left: Moneypenny's own tools only without one; with one, the repositories cloned into
    /// The Station's own directories, which an assistant's interpreters may never read.
    fn station_paths(&self) -> Vec<String> {
        self.state
            .station
            .protected_paths()
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect()
    }

    /// `area` and the file tools for `personal/` and `scratch/`, its standing text naming
    /// `skills`, those installed.
    pub(super) async fn workspace(
        &self,
        job: &AssistantJob,
        area: &str,
        skills: &[String],
    ) -> Result<(AssistantMode, Option<SharedWorkspace>, Vec<String>), String> {
        let Some(wanted) = job.workspace.clone() else {
            let mode = AssistantMode {
                station_paths: self.station_paths(),
                ..AssistantMode::moneypenny()
            };
            return Ok((mode, None, Vec::new()));
        };
        let area = PathBuf::from(area);
        let (context, repos) = context_file(&area)
            .zip(repos_dir(&area))
            .ok_or("the conversation's directory has no parent")?;
        let houses = self.houses.clone();
        let conversation = job.conversation_id.clone();
        let file = context.clone();
        let skills = skills.to_vec();
        let (bounds, limits) = (self.tables)();
        let (workspace, notices) = tokio::task::spawn_blocking(move || {
            Workspace::prepare(
                &houses,
                &area,
                &repos,
                &file,
                &conversation,
                &wanted,
                &skills,
                &limits,
                &bounds,
            )
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|reason| format!("the assistant's workspace could not be prepared: {reason}"))?;
        for notice in &notices {
            (self.log)(&format!(
                "assistant conversation {}: {notice}",
                conversation_digest(&job.conversation_id)
            ));
        }
        let mode = AssistantMode {
            files: vec![PERSONAL.to_owned(), SCRATCH.to_owned()],
            context_file: Some(context.to_string_lossy().into_owned()),
            station_paths: self.station_paths(),
            ..AssistantMode::moneypenny()
        };
        Ok((mode, Some(Arc::new(Mutex::new(workspace))), notices))
    }

    /// Stops the answer the conversation's harness is giving, through its handler's
    /// interrupt; its pump reports `interrupted` when the turn ends. A harness that is not
    /// answering, or not running here, is left as it is.
    pub(super) async fn interrupt(&self, conversation: &str) -> Result<(), String> {
        // A message moving to another route is stopped where it is; the walk owes the Stop to
        // the harness it starts.
        if self.moves.interrupt(conversation) {
            return Ok(());
        }
        let Some((run, flags, _, _, _)) = self.running(conversation) else {
            return Ok(());
        };
        if !flags.busy.load(Ordering::Acquire) {
            return Ok(());
        }
        flags.interrupting.store(true, Ordering::Release);
        let interrupted = tokio::task::spawn_blocking(move || {
            run.read()
                .map_err(|_| "assistant Run lock failed".to_owned())?
                .interrupt()
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())
        .and_then(|interrupted| interrupted);
        if interrupted.is_err() {
            flags.interrupting.store(false, Ordering::Release);
        }
        interrupted.map_err(|error| format!("the harness could not be interrupted: {error}"))
    }

    /// Asks the conversation's harness to close; its pump reports `closed`.
    pub(super) fn close(&self, conversation: &str) {
        self.moves.close(conversation);
        if let Ok(live) = self.live.lock()
            && let Some(entry) = live.get(conversation)
        {
            entry.flags.stop.store(true, Ordering::Release);
        }
    }

    /// Records `job` as the message of `flags`' turn and tells whether that turn was already being
    /// answered, in which case it is not sent again at a limit; `None` while the turn's message
    /// moves to another route.
    pub(super) fn join_turn(flags: &Flags, job: &AssistantJob) -> Result<Option<bool>, String> {
        let mut turn = flags
            .turn
            .lock()
            .map_err(|_| "assistant lock failed".to_owned())?;
        if flags.moving.load(Ordering::Acquire) {
            return Ok(None);
        }
        flags.interrupting.store(false, Ordering::Release);
        let answering = flags.busy.swap(true, Ordering::AcqRel);
        *turn = (!answering).then(|| job.clone());
        Ok(Some(answering))
    }

    /// Waits while `conversation`'s message moves to another route, which ends when a route
    /// took it or none could.
    pub(super) async fn wait_moved(&self, conversation: &str) {
        while self.moves.under_way(conversation) && !self.state.stopping.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits up to `wait` for `conversation`'s harness to have closed.
    pub(super) async fn wait_closed(&self, conversation: &str, wait: Duration) {
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline
            && self
                .live
                .lock()
                .is_ok_and(|live| live.contains_key(conversation))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Closes every harness, for a stopping Station.
    pub(super) fn close_all(&self) {
        if let Ok(live) = self.live.lock() {
            for entry in live.values() {
                entry.flags.stop.store(true, Ordering::Release);
            }
        }
    }

    pub(super) fn known_run(&self, conversation: &str) -> Option<String> {
        self.known
            .lock()
            .ok()?
            .get(conversation)
            .map(|(run, _)| run.clone())
    }

    pub(super) fn known_route(&self, conversation: &str) -> Option<RouteRef> {
        self.known
            .lock()
            .ok()?
            .get(conversation)
            .and_then(|(_, route)| route.clone())
    }

    /// The conversation's working directory, made empty-if-new; the same path on every start.
    pub(super) fn area(&self, conversation: &str) -> Result<String, String> {
        let mut areas = self
            .areas
            .lock()
            .map_err(|_| "assistant lock failed".to_owned())?;
        let root = match &*areas {
            Some(root) => root.path.clone(),
            None => areas.insert(new_root()?).path.clone(),
        };
        let area = root.join(conversation_digest(conversation));
        std::fs::create_dir_all(&area)
            .map_err(|error| format!("assistant working directory not made: {error}"))?;
        Ok(area.to_string_lossy().into_owned())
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
    async fn a_message_starts_a_restricted_harness_and_the_next_one_reaches_it_warm() {
        let fixture = on_station(
            &format!("{AGENTS}[assistant]\nloadouts = [\"moneypenny\"]\n"),
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        fixture
            .desk
            .handle(job("c-1", "Which Stations are busy?"))
            .await;
        until(|| kinds(&fixture, "c-1").contains(&AssistantEventKind::Completed)).await;
        assert_eq!(
            kinds(&fixture, "c-1"),
            [
                AssistantEventKind::Accepted,
                AssistantEventKind::Text,
                AssistantEventKind::Completed
            ],
            "the harness's own bookkeeping is not shown"
        );
        let start = fixture.asked.lock().unwrap().starts[0].clone();
        assert_eq!(
            start.assistant,
            Some(AssistantMode::moneypenny()),
            "only Moneypenny's MCP server"
        );
        assert!(!start.answer_only && !start.project_settings && !start.project_mcp);
        assert_eq!(start.clearance, "desk");
        assert_eq!(
            (start.model.as_deref(), start.effort.as_deref()),
            (Some("sonnet"), Some("low"))
        );
        assert_eq!(
            start.initial_context,
            [
                "You serve the operator.",
                "You are Moneypenny.",
                "Earlier in this conversation: hello."
            ],
            "a harness started afresh gets the recap"
        );
        assert_eq!(
            start
                .environment
                .get(ASSISTANT_MCP_URL_ENV)
                .map(String::as_str),
            Some("https://exports.example/v1/moneypenny/mcp")
        );
        assert!(start.environment.contains_key(ASSISTANT_MCP_TOKEN_ENV));
        assert!(start.environment.contains_key("CLAUDE_CODE_OAUTH_TOKEN"));
        assert!(
            !start.environment.contains_key("LOADOUT_SECRET"),
            "nothing else of the Agent's environment"
        );
        assert_eq!(
            start.environment.get("PATH").map(String::as_str),
            Some("/opt/moneypenny/bin"),
            "her harness finds its program on what her loadout sets"
        );
        assert!(
            !start.environment.contains_key("LOADOUT_TOOL_MODE"),
            "of her loadout's env too, only what reaches the model"
        );
        let area = Path::new(&start.working_directory);
        assert!(area.is_dir());
        assert_eq!(
            std::fs::read_dir(area).unwrap().count(),
            0,
            "it starts empty"
        );

        fixture.desk.handle(job("c-1", "And now?")).await;
        until(|| {
            kinds(&fixture, "c-1")
                .iter()
                .filter(|kind| **kind == AssistantEventKind::Completed)
                .count()
                == 2
        })
        .await;
        {
            let asked = fixture.asked.lock().unwrap();
            assert_eq!(asked.starts.len(), 1, "the running harness took it");
            assert_eq!(asked.messages, ["And now?"]);
        }
        let run_ids = fixture
            .reports
            .lock()
            .unwrap()
            .iter()
            .filter(|report| report.job_id.is_none())
            .all(|report| report.run_id.as_deref() == Some("provider-assistant-1"));
        assert!(run_ids);
        fixture.desk.close_all();
        until(|| kinds(&fixture, "c-1").contains(&AssistantEventKind::Closed)).await;
        until(|| !area.exists()).await;
    }

    #[tokio::test]
    async fn each_conversation_has_its_own_directory() {
        let fixture = fixture(true, IDLE);
        fixture.desk.handle(job("c-a", "one")).await;
        fixture.desk.handle(job("c-b", "two")).await;
        until(|| fixture.asked.lock().unwrap().starts.len() == 2).await;
        let asked = fixture.asked.lock().unwrap();
        let (a, b) = (
            Path::new(&asked.starts[0].working_directory),
            Path::new(&asked.starts[1].working_directory),
        );
        assert_ne!(a, b);
        assert_eq!(a.parent(), b.parent());
        drop(asked);
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn a_run_that_cannot_resume_starts_afresh_and_bad_jobs_are_rejected() {
        let fixture = fixture(false, IDLE);
        let mut resumed = job("c-3", "hello again");
        resumed.run_id = Some("gone".to_owned());
        fixture.desk.handle(resumed).await;
        until(|| kinds(&fixture, "c-3").contains(&AssistantEventKind::Completed)).await;
        assert_eq!(fixture.asked.lock().unwrap().starts.len(), 1);

        let mut stranger = job("c-4", "hi");
        stranger.agent_id = "nobody".to_owned();
        fixture.desk.handle(stranger).await;
        let mut wrong_handler = job("c-5", "hi");
        wrong_handler.agent_id = "007".to_owned();
        fixture.desk.handle(wrong_handler).await;
        let mut bad = job("c-6", "hi");
        bad.mcp_token = "short".to_owned();
        fixture.desk.handle(bad).await;
        fixture
            .desk
            .handle(job("c-7", "fills the second slot"))
            .await;
        fixture.desk.handle(job("c-8", "one too many")).await;
        for conversation in ["c-4", "c-5", "c-6", "c-8"] {
            assert_eq!(
                kinds(&fixture, conversation),
                [AssistantEventKind::Rejected],
                "{conversation}"
            );
        }
        let reports = fixture.reports.lock().unwrap();
        let reason = |conversation: &str| {
            reports
                .iter()
                .find(|report| report.conversation_id == conversation)
                .and_then(|report| report.events[0].text.clone())
                .unwrap()
        };
        assert!(reason("c-5").contains("mock-agent"), "{}", reason("c-5"));
        assert!(reason("c-8").contains("as many"), "{}", reason("c-8"));
        drop(reports);
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn the_rosters_assistant_limits_bound_each_job_and_report() {
        let agents = format!(
            "{AGENTS}[assistant.limits]
message_bytes = 8
event_bytes = 7
"
        );
        let fixture = on_station(
            &agents,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        fixture.desk.handle(job("c-long", "123456789")).await;
        assert_eq!(kinds(&fixture, "c-long"), [AssistantEventKind::Rejected]);
        fixture.desk.handle(job("c-short", "12345678")).await;
        until(|| kinds(&fixture, "c-short").contains(&AssistantEventKind::Completed)).await;
        let reports = fixture.reports.lock().unwrap();
        let texts: Vec<&str> = reports
            .iter()
            .flat_map(|report| report.events.iter())
            .filter_map(|event| event.text.as_deref())
            .collect();
        assert!(texts.contains(&"message"), "the refusal, cut: {texts:?}");
        assert!(texts.iter().all(|text| text.len() <= 7), "{texts:?}");
        drop(reports);
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn no_event_of_a_turn_is_reported_before_its_slow_accepted() {
        let mut fixture = fixture(true, IDLE);
        // Each turn reports `text` and `completed`.
        let answers = slow_gateway(&mut fixture, 2, false);
        fixture.desk.handle(job("c-slow", "first")).await;
        assert_eq!(
            kinds(&fixture, "c-slow").first(),
            Some(&AssistantEventKind::Accepted),
            "the desk waits for the gateway to take its answer"
        );
        until(|| kinds(&fixture, "c-slow").contains(&AssistantEventKind::Completed)).await;
        // The warm harness's turn too.
        fixture.desk.handle(job("c-slow", "second")).await;
        until(|| {
            kinds(&fixture, "c-slow")
                .iter()
                .filter(|kind| **kind == AssistantEventKind::Completed)
                .count()
                == 2
        })
        .await;
        assert_eq!(
            kinds(&fixture, "c-slow"),
            [
                AssistantEventKind::Accepted,
                AssistantEventKind::Text,
                AssistantEventKind::Completed,
                AssistantEventKind::Accepted,
                AssistantEventKind::Text,
                AssistantEventKind::Completed
            ]
        );
        let held: Vec<usize> = answers.lock().unwrap().iter().map(|(_, n)| *n).collect();
        assert_eq!(
            held,
            [2, 2],
            "each turn was over while its accepted was on its way"
        );
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn a_warm_harness_restarts_when_the_job_carries_a_new_token() {
        let fixture = fixture(true, IDLE);
        // A long way from the margin either way: only the token itself differs.
        fixture.desk.handle(job("c-t", "first")).await;
        until(|| kinds(&fixture, "c-t").contains(&AssistantEventKind::Completed)).await;
        fixture.desk.handle(job("c-t", "second")).await;
        until(|| fixture.asked.lock().unwrap().messages.len() == 1).await;
        assert!(
            fixture.asked.lock().unwrap().resumes.is_empty(),
            "the same token reaches it warm"
        );

        let mut third = job("c-t", "third");
        third.mcp_token = "fresh-conversation-token-".repeat(2);
        fixture.desk.handle(third).await;
        until(|| fixture.asked.lock().unwrap().resumes.len() == 1).await;
        let asked = fixture.asked.lock().unwrap();
        assert_eq!(
            asked.resumes[0]
                .environment
                .get(ASSISTANT_MCP_TOKEN_ENV)
                .map(String::as_str),
            Some("fresh-conversation-token-fresh-conversation-token-")
        );
        assert_eq!(asked.messages.len(), 1, "not sent to the old harness");
        drop(asked);
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn a_token_about_to_expire_restarts_the_harness_with_the_new_one() {
        let fixture = fixture(true, IDLE);
        let mut first = job("c-9", "first");
        first.token_expires_at = unix_now() + 30.0;
        fixture.desk.handle(first).await;
        until(|| kinds(&fixture, "c-9").contains(&AssistantEventKind::Completed)).await;
        let mut second = job("c-9", "second");
        second.mcp_token = "fresh-conversation-token-".repeat(2);
        fixture.desk.handle(second).await;
        until(|| fixture.asked.lock().unwrap().resumes.len() == 1).await;
        let asked = fixture.asked.lock().unwrap();
        assert_eq!(
            asked.resumes[0]
                .environment
                .get(ASSISTANT_MCP_TOKEN_ENV)
                .map(String::as_str),
            Some("fresh-conversation-token-fresh-conversation-token-")
        );
        assert!(asked.messages.is_empty(), "not sent to the old harness");
        drop(asked);
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn a_harness_that_dies_is_reported_with_its_reason_and_frees_its_slot() {
        let fixture = scripted(true, IDLE, Script::Dies, Script::Answers);
        fixture.desk.handle(job("c-dead", "hello")).await;
        until(|| kinds(&fixture, "c-dead").contains(&AssistantEventKind::Closed)).await;
        failed_then_closed(&fixture, "c-dead");
        let reason = text_of(&fixture, "c-dead", AssistantEventKind::Failed).unwrap();
        assert!(reason.contains("the stored login has expired"), "{reason}");
        assert!(
            fixture.desk.live.lock().unwrap().is_empty(),
            "its slot is free"
        );
        let area = fixture.asked.lock().unwrap().starts[0]
            .working_directory
            .clone();
        until(|| !Path::new(&area).exists()).await;
    }

    #[tokio::test]
    async fn a_harness_found_dead_between_turns_is_resumed_for_the_message() {
        let fixture = scripted(true, IDLE, Script::Gone, Script::Answers);
        fixture.desk.handle(job("c-gone", "first")).await;
        until(|| kinds(&fixture, "c-gone").contains(&AssistantEventKind::Completed)).await;
        fixture.desk.handle(job("c-gone", "second")).await;
        until(|| {
            kinds(&fixture, "c-gone")
                .iter()
                .filter(|kind| **kind == AssistantEventKind::Completed)
                .count()
                == 2
        })
        .await;
        assert!(
            !kinds(&fixture, "c-gone").contains(&AssistantEventKind::Rejected),
            "the message is not lost to the dead connection"
        );
        let notice =
            text_of(&fixture, "c-gone", AssistantEventKind::Notice).expect("the person is told");
        assert!(notice.contains("stopped between messages"), "{notice}");
        let asked = fixture.asked.lock().unwrap();
        assert_eq!(asked.resumes.len(), 1);
        assert_eq!(asked.resumes[0].message.as_deref(), Some("second"));
        drop(asked);
        assert!(
            fixture
                .logged
                .lock()
                .unwrap()
                .iter()
                .any(|line| line.contains("the harness is gone")),
        );
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn an_interrupt_stops_the_answer_through_the_handler_and_keeps_the_harness() {
        let fixture = scripted(true, IDLE, Script::Works, Script::Answers);
        fixture.desk.handle(interruption("c-stop", "early")).await;
        assert_eq!(
            kinds(&fixture, "c-stop"),
            [AssistantEventKind::Accepted],
            "with no harness running it is a no-op"
        );

        fixture.desk.handle(job("c-stop", "a long answer")).await;
        until(|| kinds(&fixture, "c-stop").contains(&AssistantEventKind::Text)).await;
        fixture.desk.handle(interruption("c-stop", "now")).await;
        until(|| kinds(&fixture, "c-stop").contains(&AssistantEventKind::Interrupted)).await;
        assert_eq!(fixture.asked.lock().unwrap().interrupts, 1);
        let mut reported = kinds(&fixture, "c-stop");
        reported.retain(|kind| *kind != AssistantEventKind::Accepted);
        assert_eq!(
            reported,
            [AssistantEventKind::Text, AssistantEventKind::Interrupted],
            "the turn the handler ended is reported as interrupted, not completed"
        );

        // The harness is idle now: another interrupt does nothing, and it takes the next
        // message itself.
        fixture.desk.handle(interruption("c-stop", "again")).await;
        fixture.desk.handle(job("c-stop", "next")).await;
        until(|| fixture.asked.lock().unwrap().messages == ["next"]).await;
        let asked = fixture.asked.lock().unwrap();
        assert_eq!(asked.interrupts, 1, "an idle harness is not interrupted");
        assert_eq!(asked.starts.len(), 1, "the harness kept running");
        drop(asked);
        assert!(!kinds(&fixture, "c-stop").contains(&AssistantEventKind::Closed));
        fixture.desk.close_all();
    }

    /// Claude Code reads the message before it says whether the Run it was asked to
    /// resume exists, so a resume can fail after the harness started.
    #[tokio::test]
    async fn a_resumed_harness_that_fails_before_confirming_its_run_starts_afresh() {
        let fixture = scripted(true, IDLE, Script::Answers, Script::Dies);
        let mut resumed = job("c-gone", "hello again");
        resumed.run_id = Some("gone".to_owned());
        fixture.desk.handle(resumed).await;
        until(|| kinds(&fixture, "c-gone").contains(&AssistantEventKind::Completed)).await;
        assert!(
            !kinds(&fixture, "c-gone").contains(&AssistantEventKind::Failed),
            "the failed resume is the Station's to report, not the conversation's"
        );
        let asked = fixture.asked.lock().unwrap();
        assert_eq!((asked.resumes.len(), asked.starts.len()), (1, 1));
        assert_eq!(asked.starts[0].prompt, "hello again");
        assert!(
            asked.starts[0]
                .initial_context
                .contains(&"Earlier in this conversation: hello.".to_owned()),
            "started afresh with the recap"
        );
        drop(asked);
        fixture.desk.close_all();
    }

    /// A conversation that filled its model's context window starts afresh with its recap, and
    /// the message is taken there.
    #[tokio::test]
    async fn a_resumed_conversation_that_fills_the_context_window_starts_afresh_with_its_recap() {
        let fixture = scripted(true, IDLE, Script::Answers, Script::Fills);
        let mut resumed = job("c-full", "hello again");
        resumed.run_id = Some("long".to_owned());
        fixture.desk.handle(resumed).await;
        until(|| kinds(&fixture, "c-full").contains(&AssistantEventKind::Completed)).await;
        let shown = kinds(&fixture, "c-full");
        assert!(!shown.contains(&AssistantEventKind::Failed), "{shown:?}");
        assert!(!shown.contains(&AssistantEventKind::Limit), "{shown:?}");
        let asked = fixture.asked.lock().unwrap();
        assert_eq!((asked.resumes.len(), asked.starts.len()), (1, 1));
        assert_eq!(asked.starts[0].prompt, "hello again");
        assert!(
            asked.starts[0]
                .initial_context
                .contains(&"Earlier in this conversation: hello.".to_owned()),
            "started afresh with the recap"
        );
        drop(asked);
        fixture.desk.close_all();
    }

    /// A conversation that fills its model's window is compacted in the running harness, and the
    /// message is taken again there: no second harness starts.
    #[tokio::test]
    async fn a_conversation_that_fills_the_context_window_compacts_in_its_harness_and_answers() {
        let fixture = scripted(true, IDLE, Script::FillsOnce, Script::FillsOnce);
        fixture.desk.handle(job("c-compact", "hello")).await;
        until(|| kinds(&fixture, "c-compact").contains(&AssistantEventKind::Completed)).await;
        let shown = kinds(&fixture, "c-compact");
        assert!(!shown.contains(&AssistantEventKind::Failed), "{shown:?}");
        let asked = fixture.asked.lock().unwrap();
        assert_eq!(
            (asked.resumes.len(), asked.starts.len()),
            (0, 1),
            "no second harness"
        );
        assert_eq!(asked.commands, ["compact"]);
        assert_eq!(asked.messages, ["hello"], "the message is taken again");
        drop(asked);
        let notices: Vec<String> = fixture
            .reports
            .lock()
            .unwrap()
            .iter()
            .flat_map(|report| report.events.iter())
            .filter(|event| event.kind == AssistantEventKind::Notice)
            .filter_map(|event| event.text.clone())
            .collect();
        assert!(
            notices
                .iter()
                .any(|text| text.contains("190000 tokens before, 21000 after")),
            "the person is told what happened: {notices:?}"
        );
        fixture.desk.close_all();
    }

    /// A harness that cannot compact is cleared, and the message carries the recap.
    #[tokio::test]
    async fn a_conversation_whose_harness_cannot_compact_is_cleared_and_given_its_recap() {
        let fixture = scripted(true, IDLE, Script::FillsClears, Script::FillsClears);
        fixture.desk.handle(job("c-clear", "hello")).await;
        until(|| kinds(&fixture, "c-clear").contains(&AssistantEventKind::Completed)).await;
        let asked = fixture.asked.lock().unwrap();
        assert_eq!(asked.starts.len(), 1);
        assert_eq!(asked.commands, ["clear"]);
        assert_eq!(asked.messages.len(), 1);
        assert!(
            asked.messages[0].starts_with("Earlier in this conversation: hello.")
                && asked.messages[0].ends_with("hello"),
            "{:?}",
            asked.messages
        );
        drop(asked);
        fixture.desk.close_all();
    }

    /// One that was started afresh and fills the window too has nothing more to drop: the
    /// person is told it failed, and no third harness starts.
    #[tokio::test]
    async fn a_fresh_conversation_that_fills_the_context_window_fails_with_the_reason() {
        let fixture = scripted(true, IDLE, Script::Fills, Script::Answers);
        fixture.desk.handle(job("c-full-2", "hello")).await;
        until(|| kinds(&fixture, "c-full-2").contains(&AssistantEventKind::Failed)).await;
        assert_eq!(fixture.asked.lock().unwrap().starts.len(), 1);
        fixture.desk.close_all();
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn what_she_held_goes_on_waiting_when_the_next_message_starts_her_again() {
        let fixture = cable_fixture(Duration::from_millis(100));
        let first = hold_a_cable(&fixture, "c-next", "k-first").await;
        until(|| kinds(&fixture, "c-next").contains(&AssistantEventKind::Closed)).await;
        until(|| fixture.desk.live.lock().unwrap().is_empty()).await;

        // She resumes, holds a second, and both stay for the person, across the two harnesses.
        let second = hold_a_cable(&fixture, "c-next", "k-second").await;
        fixture.desk.handle(second).await;
        let answer = job_answer(&fixture, "confirm-k-second").unwrap();
        assert_eq!(answer.0, AssistantEventKind::Accepted, "{answer:?}");
        fixture.desk.handle(first).await;
        let answer = job_answer(&fixture, "confirm-k-first").unwrap();
        assert_eq!(answer.0, AssistantEventKind::Accepted, "{answer:?}");
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn cable_grants_give_her_a_cable_server_that_sends_for_the_person() {
        use rmcp::model::{CallToolRequestParams, ContentBlock};

        use crate::directorates::section_00::assistant::{
            ASSISTANT_CABLE_MCP_TOKEN_ENV, ASSISTANT_CABLE_MCP_URL_ENV, AssistantCableDecision,
            AssistantCableGrant,
        };

        let fixture = cable_fixture(IDLE);
        let registry = fixture.desk.state.intake.clone();
        let mut granted = job("c-cable", "Ask 008 whether the build is green.");
        granted.person_id = Some("person-007".to_owned());
        granted.cables = vec![AssistantCableGrant {
            operation: "G".to_owned(),
            send: true,
            read: true,
        }];
        fixture.desk.handle(granted.clone()).await;
        until(|| kinds(&fixture, "c-cable").contains(&AssistantEventKind::Completed)).await;
        let start = fixture.asked.lock().unwrap().starts[0].clone();
        assert_eq!(
            start.assistant,
            Some(AssistantMode::moneypenny().cables()),
            "her own server and the Station's Cable server"
        );
        let url = start.environment[ASSISTANT_CABLE_MCP_URL_ENV].clone();
        let token = start.environment[ASSISTANT_CABLE_MCP_TOKEN_ENV].clone();

        // The harness calls the Cable server, as Claude Code would.
        let client = cable_client(&url, &token).await;
        let send = |operation: &str, key: &str| {
            let arguments = serde_json::json!({
                "operation": operation, "scope": "agent", "target": "008",
                "body": "Is the build green?", "idempotency_key": key
            });
            client.call_tool(
                CallToolRequestParams::new("send_cable")
                    .with_arguments(serde_json::from_value(arguments).unwrap()),
            )
        };
        let text = |result: rmcp::model::CallToolResult| match result.content.first() {
            Some(ContentBlock::Text(text)) => text.text.clone(),
            _ => panic!("the tool answers in text"),
        };
        assert_eq!(
            text(send("H", "k0").await.unwrap()),
            "Cable target is unavailable or not authorized",
            "no grant in Operation H"
        );
        // A send waits for the person, and nothing has left.
        let held = text(send("G", "k1").await.unwrap());
        assert!(
            held.starts_with("Held for the person's confirmation"),
            "{held}"
        );
        until(|| kinds(&fixture, "c-cable").contains(&AssistantEventKind::CableProposal)).await;
        assert!(!kinds(&fixture, "c-cable").contains(&AssistantEventKind::CableSent));
        let proposal = fixture
            .reports
            .lock()
            .unwrap()
            .iter()
            .flat_map(|report| report.events.iter())
            .find_map(|event| {
                event
                    .cable
                    .clone()
                    .filter(|_| event.kind == AssistantEventKind::CableProposal)
            })
            .unwrap();
        let mut confirm = job("c-cable", "unused");
        confirm.job_id = "confirm-1".to_owned();
        confirm.message = String::new();
        confirm.cable_confirm = Some(AssistantCableDecision {
            id: proposal.id.clone(),
            digest: proposal.digest.clone(),
        });
        let answer = |job_id: &str| {
            fixture
                .reports
                .lock()
                .unwrap()
                .iter()
                .find(|report| report.job_id.as_deref() == Some(job_id))
                .map(|report| report.events[0].kind.clone())
        };
        // A confirmation past its time limit sends nothing; the Cable stays held.
        let mut late = confirm.clone();
        late.job_id = "confirm-late".to_owned();
        late.token_expires_at = unix_now() - 1.0;
        fixture.desk.handle(late).await;
        assert_eq!(answer("confirm-late"), Some(AssistantEventKind::Rejected));
        fixture.desk.handle(confirm.clone()).await;
        assert_eq!(answer("confirm-1"), Some(AssistantEventKind::Accepted));
        let confirmed_sends: Vec<_> = fixture
            .reports
            .lock()
            .unwrap()
            .iter()
            .flat_map(|report| report.events.iter())
            .filter(|event| event.kind == AssistantEventKind::CableSent)
            .filter_map(|event| event.cable.clone())
            .filter(|cable| cable.id == proposal.id)
            .collect();
        assert_eq!(confirmed_sends.len(), 1);
        let cable = registry
            .get_cable(confirmed_sends[0].cable_id.as_deref().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(cable.on_behalf_of(), Some("person-007"));
        assert!(
            registry
                .audit_records()
                .unwrap()
                .iter()
                .any(|record| record.action == "cable.send" && record.actor == "person-007")
        );
        confirm.job_id = "confirm-2".to_owned();
        fixture.desk.handle(confirm).await;
        assert_eq!(
            answer("confirm-2"),
            Some(AssistantEventKind::Rejected),
            "a held Cable is sent once"
        );
        client.cancel().await.unwrap();
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn hidden_files_in_her_repository_are_never_saved() {
        let people = tempfile::tempdir().unwrap();
        let fixture = git_fixture(people.path(), Script::Works);
        let bare = people.path().join("eve.git");
        fixture
            .desk
            .handle(working("c-d", "Take notes.", workspace(&bare)))
            .await;
        until(|| kinds(&fixture, "c-d").contains(&AssistantEventKind::Text)).await;
        let start = fixture.asked.lock().unwrap().starts[0].clone();
        let personal = PathBuf::from(&start.working_directory).join("personal");
        std::fs::write(personal.join(".gitattributes"), "* filter=lfs diff=lfs\n").unwrap();
        std::fs::write(personal.join(".gitmodules"), "[submodule \"x\"]\n").unwrap();
        std::fs::create_dir_all(personal.join("notes")).unwrap();
        std::fs::write(personal.join("notes").join(".hidden"), "hidden").unwrap();
        std::fs::write(personal.join("notes").join("a.md"), "a\n").unwrap();
        fixture.desk.handle(interruption("c-d", "done")).await;
        until(|| kinds(&fixture, "c-d").contains(&AssistantEventKind::Interrupted)).await;
        let files = git(&bare, &["ls-tree", "-r", "--name-only", "main"]);
        assert!(files.contains("notes/a.md"), "{files}");
        assert!(!files.contains("/.") && !files.starts_with('.'), "{files}");
        fixture.desk.close_all();
    }

    /// A shared repository `ops` under `root` whose `main` holds `handbook.md`, and which
    /// takes pushes to it.
    fn shared_ops(root: &Path) -> PathBuf {
        let ops = root.join("ops");
        std::fs::create_dir_all(&ops).unwrap();
        git(&ops, &["init", "--quiet", "--initial-branch=main"]);
        commit_ops(&ops, "# Handbook\n");
        git(
            &ops,
            &["config", "receive.denyCurrentBranch", "updateInstead"],
        );
        ops
    }

    /// Commits `text` as `handbook.md` of `ops`, as someone else.
    fn commit_ops(ops: &Path, text: &str) {
        std::fs::write(ops.join("handbook.md"), text).unwrap();
        git(ops, &["add", "handbook.md"]);
        git(
            ops,
            &[
                "-c",
                "user.name=Q",
                "-c",
                "user.email=q@example.invalid",
                "commit",
                "--quiet",
                "-m",
                "edit",
            ],
        );
    }

    #[tokio::test]
    async fn shared_repositories_are_checked_out_and_a_shared_commit_lands_on_main() {
        let repos = tempfile::tempdir().unwrap();
        let fixture = git_fixture(repos.path(), Script::Answers);
        let ops = shared_ops(repos.path());
        let mut wanted = workspace(&repos.path().join("eve.git"));
        wanted
            .shared
            .insert("ops".to_owned(), ops.to_string_lossy().into_owned());
        wanted.shared.insert(
            "gone".to_owned(),
            repos
                .path()
                .join("gone")
                .join("missing.git")
                .to_string_lossy()
                .into_owned(),
        );
        fixture.desk.handle(working("c-s", "hello", wanted)).await;
        until(|| kinds(&fixture, "c-s").contains(&AssistantEventKind::Completed)).await;
        let start = fixture.asked.lock().unwrap().starts[0].clone();
        let area = Path::new(&start.working_directory);
        assert!(area.join("shared").join("ops").join("handbook.md").exists());
        assert!(!area.join("shared").join("gone").exists());
        let notices: Vec<String> = events(&fixture, "c-s")
            .into_iter()
            .filter(|event| event.kind == AssistantEventKind::Notice)
            .filter_map(|event| event.text)
            .collect();
        assert!(
            notices.iter().any(|notice| notice.contains("\"gone\"")),
            "{notices:?}"
        );
        assert!(
            !repos.path().join("gone").join("missing.git").exists(),
            "a shared one is never made"
        );

        let change = AssistantChange::new(BTreeMap::from([(
            "handbook.md".to_owned(),
            Some("# Handbook\n\nOn call: Q.\n".to_owned()),
        )]));
        fixture.desk.handle(committing("c-s", &ops, change)).await;
        let landed = events(&fixture, "c-s")
            .into_iter()
            .rfind(|event| event.kind == AssistantEventKind::Accepted)
            .and_then(|event| event.text)
            .unwrap();
        assert!(landed.starts_with("committed "), "{landed}");
        assert!(git(&ops, &["show", "main:handbook.md"]).contains("On call: Q."));
        assert_eq!(
            git(&ops, &["log", "-1", "--format=%an <%ae>", "main"]).trim(),
            "Eve Moneypenny <eve@example.invalid>"
        );
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn a_shared_change_confirmed_after_its_file_changed_on_main_is_refused() {
        let repos = tempfile::tempdir().unwrap();
        let fixture = git_fixture(repos.path(), Script::Reads);
        let ops = shared_ops(repos.path());
        let mut wanted = workspace(&repos.path().join("eve.git"));
        wanted
            .shared
            .insert("ops".to_owned(), ops.to_string_lossy().into_owned());
        let call = |tool: &str, group: &str, path: &str| {
            format!(
                "{tool} {{\"group\": \"{group}\", \"path\": \
                 \"{path}\", \"content\": \"On call: Q.\\n\", \"message\": \"Name who is on \
                 call\"}}"
            )
        };
        let claude = "mcp__moneypenny__propose_shared_change";
        // Codex announces the same call as an MCP tool call item of her server.
        let codex = "codex:propose_shared_change";
        for (n, (tool, group, path)) in [
            (claude, "ops", "handbook.md"),
            (claude, "ops", "rota.md"),
            (claude, "gone", "handbook.md"),
            (codex, "ops", "handbook.md"),
        ]
        .into_iter()
        .enumerate()
        {
            fixture
                .desk
                .handle(working("c-s", &call(tool, group, path), wanted.clone()))
                .await;
            until(|| {
                kinds(&fixture, "c-s")
                    .iter()
                    .filter(|kind| **kind == AssistantEventKind::Completed)
                    .count()
                    > n
            })
            .await;
        }
        let reported: Vec<AssistantSharedBase> = events(&fixture, "c-s")
            .into_iter()
            .filter(|event| event.kind == AssistantEventKind::Tool)
            .flat_map(|event| event.shared)
            .collect();
        let content = workspace::sha256_hex(b"On call: Q.\n");
        assert_eq!(
            reported,
            [
                AssistantSharedBase {
                    group: "ops".to_owned(),
                    path: "handbook.md".to_owned(),
                    content: content.clone(),
                    base: Some(workspace::sha256_hex(b"# Handbook\n")),
                },
                AssistantSharedBase {
                    group: "ops".to_owned(),
                    path: "rota.md".to_owned(),
                    content: content.clone(),
                    base: None,
                },
                AssistantSharedBase {
                    group: "ops".to_owned(),
                    path: "handbook.md".to_owned(),
                    content,
                    base: Some(workspace::sha256_hex(b"# Handbook\n")),
                },
            ],
            "a repository not checked out gives no base; Codex's call gives one as Claude's"
        );
        // The change as Universal Exports makes it from her call and its base.
        let change = |base: &AssistantSharedBase| {
            AssistantChange::based(
                BTreeMap::from([(base.path.clone(), Some("On call: Q.\n".to_owned()))]),
                BTreeMap::from([(base.path.clone(), base.base.clone())]),
            )
        };

        // Meanwhile someone else changed the handbook on `main`.
        commit_ops(&ops, "# Handbook\n\nOn call: M.\n");
        fixture
            .desk
            .handle(committing("c-s", &ops, change(&reported[0])))
            .await;
        let refused = events(&fixture, "c-s")
            .into_iter()
            .rfind(|event| event.kind == AssistantEventKind::Rejected)
            .and_then(|event| event.text)
            .unwrap_or_default();
        assert!(refused.contains("handbook.md changed on main"), "{refused}");
        assert_eq!(
            git(&ops, &["show", "main:handbook.md"]),
            "# Handbook\n\nOn call: M.\n"
        );

        // A file nobody has made since lands.
        fixture
            .desk
            .handle(committing("c-s", &ops, change(&reported[1])))
            .await;
        let landed = events(&fixture, "c-s")
            .into_iter()
            .rfind(|event| event.kind == AssistantEventKind::Accepted)
            .and_then(|event| event.text)
            .unwrap_or_default();
        assert!(landed.starts_with("committed "), "{landed}");
        assert_eq!(git(&ops, &["show", "main:rota.md"]), "On call: Q.\n");
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn an_elevated_station_refuses_her_unless_the_roster_allows_it() {
        for probe in [Ok(true), Err(std::io::Error::other("whoami did not run"))] {
            let fixture = on_station(AGENTS, probe, true, IDLE, Script::Answers, Script::Answers);
            fixture.desk.handle(job("c-e", "hello")).await;
            assert_eq!(kinds(&fixture, "c-e"), [AssistantEventKind::Rejected]);
            let reason = events(&fixture, "c-e")[0].text.clone().unwrap();
            assert!(reason.contains("assistant.allow_elevated"), "{reason}");
            assert!(fixture.asked.lock().unwrap().starts.is_empty());
        }

        let allowed = format!("{AGENTS}[assistant]\nallow_elevated = true\n");
        let fixture = on_station(
            &allowed,
            Ok(true),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        fixture.desk.handle(job("c-e", "hello")).await;
        until(|| kinds(&fixture, "c-e").contains(&AssistantEventKind::Completed)).await;
        let risks: Vec<_> = events(&fixture, "c-e")
            .into_iter()
            .filter(|event| event.kind == AssistantEventKind::Notice)
            .filter_map(|event| event.text)
            .collect();
        assert!(
            risks
                .iter()
                .any(|line| line.starts_with("Risk status:") && line.contains("elevated rights")),
            "{risks:?}"
        );
        let roster = fixture.desk.state.current().roster.clone();
        let facts = StationFacts::of(&roster, None, None, None, true);
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_facts(&facts)
            .unwrap();
        assert!(
            findings
                .found
                .iter()
                .any(|f| f.key == "assistant.runs_elevated_by_allowance"),
            "the policy names elevated placement: {:?}",
            findings.places()
        );
        fixture.desk.close_all();

        let plain = on_station(
            AGENTS,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        plain.desk.handle(job("c-e", "hello")).await;
        until(|| kinds(&plain, "c-e").contains(&AssistantEventKind::Completed)).await;
        assert!(plain.logged.lock().unwrap().is_empty(), "nothing is logged");
        plain.desk.close_all();
    }

    /// A message job that asks for `reach`.
    fn reaching(
        job: AssistantJob,
        interpreters: &[&str],
        policy: &str,
        hosts: &[&str],
    ) -> AssistantJob {
        AssistantJob {
            reach: crate::directorates::section_00::assistant::AssistantReach {
                interpreters: interpreters.iter().map(|name| (*name).to_owned()).collect(),
                network: crate::directorates::section_00::agent::RunNetwork {
                    policy: serde_json::from_value(policy.into()).unwrap(),
                    allowed_hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
                    ..Default::default()
                },
                unsandboxed_scripts: true,
            },
            // A reach is for a named person; with none the Station takes the strictest.
            person_id: job.person_id.or_else(|| Some("eve".to_owned())),
            ..job
        }
    }

    #[tokio::test]
    async fn a_script_she_runs_is_saved_by_the_turn_and_never_reaches_past_the_stations_roster() {
        let people = tempfile::tempdir().unwrap();
        let agents = station_agents_with(
            people.path(),
            "interpreters = ['python3', 'node']\nnetwork = 'limited'\nallowed_hosts = ['docs.python.org', 'pypi.org']\n",
        );
        let mut fixture = on_station(
            &agents,
            Ok(false),
            true,
            IDLE,
            Script::Computes,
            Script::Answers,
        );
        fixture.desk_mut().houses = git_houses();
        let bare = people.path().join("eve.git");
        // Universal Exports asks for more than this Station's roster gives.
        let asked = reaching(
            working("c-s", "What is six times seven?", workspace(&bare)),
            &["python3", "perl"],
            "open",
            &[],
        );
        fixture.desk.handle(asked).await;
        until(|| kinds(&fixture, "c-s").contains(&AssistantEventKind::Completed)).await;

        let start = fixture.asked.lock().unwrap().starts[0].clone();
        let mode = start.assistant.unwrap();
        assert_eq!(mode.interpreters, ["python3"], "only what both name");
        assert_eq!(
            ai6_diptel::word_of(&mode.network.policy),
            "limited",
            "never wider than the roster"
        );
        assert_eq!(mode.network.allowed_hosts, ["docs.python.org", "pypi.org"]);
        assert!(!mode.unsandboxed, "the harness has a sandbox here");
        assert_eq!(mode.read_only, ["shared", "CLAUDE.md", "AGENTS.md"]);
        // Her own configuration directory, beside the working directory, keeps the Agent's out.
        let config = start
            .environment
            .get("CLAUDE_CONFIG_DIR")
            .expect("own config dir");
        let area = PathBuf::from(&start.working_directory);
        assert_eq!(
            PathBuf::from(config).parent(),
            area.parent(),
            "beside, not inside, the working directory"
        );
        // Her own temporary directory too, so her scripts' TMPDIR is not the shared per-user
        // one; the sandbox derives it from the harness's TMPDIR.
        let temp = start.environment.get("TMPDIR").expect("own TMPDIR");
        assert_eq!(start.environment.get("CLAUDE_CODE_TMPDIR"), Some(temp));
        assert_eq!(PathBuf::from(temp).parent(), area.parent());
        assert!(temp.len() < area.to_string_lossy().len(), "kept short");
        assert!(
            !start
                .initial_context
                .iter()
                .any(|line| line.contains("Scripts are unavailable"))
        );
        assert!(
            events(&fixture, "c-s")
                .iter()
                .any(|event| event.kind == AssistantEventKind::Notice
                    && event
                        .text
                        .as_deref()
                        .is_some_and(|line| line.contains("assistant.network_reach"))),
            "the conversation reports that scripts can reach the configured hosts"
        );

        let files = git(&bare, &["ls-tree", "-r", "--name-only", "main"]);
        assert!(
            files.contains("calc.py") && files.contains("out.txt"),
            "the script and what it wrote are on main: {files}"
        );
        assert_eq!(git(&bare, &["show", "main:out.txt"]), "42\n");
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn where_the_harness_has_no_sandbox_she_runs_no_script_unless_the_roster_allows_it() {
        let windows = "Claude Code runs commands unsandboxed on native Windows; its sandbox runs \
                       on macOS, Linux and WSL2";
        let fixture = fixture(true, IDLE);
        *fixture.no_sandbox.lock().unwrap() = Some(windows.to_owned());
        let asked = reaching(job("c-n", "Run a script."), &["python3"], "denied", &[]);
        fixture.desk.handle(asked.clone()).await;
        until(|| kinds(&fixture, "c-n").contains(&AssistantEventKind::Completed)).await;
        let start = fixture.asked.lock().unwrap().starts[0].clone();
        let mode = start.assistant.unwrap();
        assert!(mode.interpreters.is_empty(), "no Bash: {mode:?}");
        assert!(!mode.unsandboxed);
        assert!(
            start.initial_context.iter().any(|line| line
                .starts_with("Scripts are unavailable on this Station")
                && line.contains("native Windows")),
            "{:?}",
            start.initial_context
        );
        let logged = fixture.logged.lock().unwrap().clone();
        assert!(
            logged.iter().any(
                |line| line.contains("scripts are unavailable on this Station")
                    && line.contains("native Windows")
            ),
            "{logged:?}"
        );
        assert!(
            !logged
                .iter()
                .any(|line| line.contains("scripts run unsandboxed")),
            "{logged:?}"
        );
        assert!(
            logged
                .iter()
                .all(|line| crate::retired_words::found_in(line).is_none()),
            "{logged:?}"
        );
        fixture.desk.close_all();

        let allowed =
            format!("{AGENTS}[assistant]\nunsandboxed_scripts = true\nnetwork = 'open'\n");
        let loose = on_station(
            &allowed,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        *loose.no_sandbox.lock().unwrap() = Some(windows.to_owned());
        loose
            .desk
            .handle(reaching(
                job("c-u", "Run a script."),
                &["python3"],
                "open",
                &[],
            ))
            .await;
        until(|| kinds(&loose, "c-u").contains(&AssistantEventKind::Completed)).await;
        let mode = loose.asked.lock().unwrap().starts[0]
            .assistant
            .clone()
            .unwrap();
        assert_eq!(mode.interpreters, ["python3"]);
        assert!(mode.unsandboxed);
        assert_eq!(ai6_diptel::word_of(&mode.network.policy), "open");
        let risks: Vec<_> = events(&loose, "c-u")
            .into_iter()
            .filter(|event| event.kind == AssistantEventKind::Notice)
            .filter_map(|event| event.text)
            .collect();
        assert!(
            risks
                .iter()
                .any(|line| line.starts_with("Risk status:") && line.contains("unsandboxed")),
            "{risks:?}"
        );
        assert!(
            risks
                .iter()
                .any(|line| line.starts_with("Risk status:")
                    && line.contains("assistant.network_reach")),
            "{risks:?}"
        );
        let roster = loose.desk.state.current().roster.clone();
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_section(
                "assistant",
                &crate::directorates::m::policies::views::AssistantKeys::of(roster.assistant()),
            )
            .unwrap();
        assert!(
            findings
                .found
                .iter()
                .any(|f| f.key == "unsandboxed_scripts"),
            "the policy names unsandboxed_scripts: {:?}",
            findings.places()
        );
        loose.desk.close_all();
    }

    #[tokio::test]
    async fn a_group_table_narrows_the_station_cap_and_a_missing_group_list_is_refused() {
        let people = tempfile::tempdir().unwrap();
        let agents = station_agents_with(
            people.path(),
            "interpreters = ['python3', 'node']\nnetwork = 'open'\n\
             [assistant.group.contractors]\ninterpreters = ['python3']\nnetwork = 'denied'\n",
        );
        let fixture = on_station(
            &agents,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );

        // A job for a contractor: the group table narrows interpreters and the network.
        let contractor = AssistantJob {
            person_id: Some("eve".to_owned()),
            groups: Some(vec!["contractors".to_owned()]),
            reach: crate::directorates::section_00::assistant::AssistantReach {
                interpreters: vec!["python3".to_owned(), "node".to_owned()],
                network: crate::directorates::section_00::agent::RunNetwork {
                    policy: crate::NetworkPolicy::Open,
                    allowed_hosts: Vec::new(),
                    ..Default::default()
                },
                unsandboxed_scripts: false,
            },
            ..job("c-g", "Hello.")
        };
        fixture.desk.handle(contractor).await;
        until(|| kinds(&fixture, "c-g").contains(&AssistantEventKind::Completed)).await;
        let mode = fixture.asked.lock().unwrap().starts[0]
            .assistant
            .clone()
            .unwrap();
        assert_eq!(
            mode.interpreters,
            ["python3"],
            "the group narrows interpreters"
        );
        assert_eq!(
            ai6_diptel::word_of(&mode.network.policy),
            "denied",
            "the group denies the network"
        );
        fixture.desk.close_all();

        // A job with no group list, while the roster narrows by group: refused, not skipped.
        let no_groups = AssistantJob {
            person_id: Some("eve".to_owned()),
            groups: None,
            images: Vec::new(),
            ..job("c-h", "Hello.")
        };
        fixture.desk.handle(no_groups).await;
        until(|| kinds(&fixture, "c-h").contains(&AssistantEventKind::Rejected)).await;
        let text = text_of(&fixture, "c-h", AssistantEventKind::Rejected).unwrap();
        assert!(text.contains("directory group"), "{text}");
    }

    #[tokio::test]
    async fn a_narrower_reach_restarts_the_running_harness_rather_than_reaching_it_warm() {
        let people = tempfile::tempdir().unwrap();
        let agents = station_agents_with(
            people.path(),
            "interpreters = ['python3']\nnetwork = 'open'\n",
        );
        let fixture = on_station(
            &agents,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        let open = |conversation: &str| AssistantJob {
            person_id: Some("eve".to_owned()),
            reach: crate::directorates::section_00::assistant::AssistantReach {
                interpreters: vec!["python3".to_owned()],
                network: crate::directorates::section_00::agent::RunNetwork {
                    policy: crate::NetworkPolicy::Open,
                    allowed_hosts: Vec::new(),
                    ..Default::default()
                },
                unsandboxed_scripts: false,
            },
            ..job(conversation, "first")
        };
        fixture.desk.handle(open("c-r")).await;
        until(|| kinds(&fixture, "c-r").contains(&AssistantEventKind::Completed)).await;
        assert_eq!(fixture.asked.lock().unwrap().starts.len(), 1);

        // The next message carries a narrower reach: the harness restarts (a second start, or
        // a resume), it is not reached warm with the open reach it began under.
        let narrowed = AssistantJob {
            person_id: Some("eve".to_owned()),
            reach: crate::directorates::section_00::assistant::AssistantReach {
                interpreters: Vec::new(),
                network: crate::directorates::section_00::agent::RunNetwork {
                    policy: crate::NetworkPolicy::Denied,
                    allowed_hosts: Vec::new(),
                    ..Default::default()
                },
                unsandboxed_scripts: false,
            },
            ..job("c-r", "second")
        };
        fixture.desk.handle(narrowed).await;
        until(|| {
            fixture
                .asked
                .lock()
                .unwrap()
                .starts
                .iter()
                .chain(std::iter::empty())
                .any(|start| start.prompt == "second")
                || !fixture.asked.lock().unwrap().resumes.is_empty()
        })
        .await;
        let asked = fixture.asked.lock().unwrap();
        let restarted = asked.starts.len() > 1 || !asked.resumes.is_empty();
        assert!(restarted, "the harness restarted on the narrower reach");
        let mode = asked
            .resumes
            .first()
            .and_then(|resume| resume.assistant.clone())
            .or_else(|| {
                asked
                    .starts
                    .get(1)
                    .and_then(|start| start.assistant.clone())
            })
            .unwrap();
        assert!(
            mode.interpreters.is_empty(),
            "the restarted harness runs no script"
        );
        assert_eq!(ai6_diptel::word_of(&mode.network.policy), "denied");
        drop(asked);
        fixture.desk.close_all();
    }

    #[tokio::test]
    async fn a_narrowed_shared_set_or_a_new_token_restarts_the_running_harness() {
        let people = tempfile::tempdir().unwrap();
        let fixture = git_fixture(people.path(), Script::Answers);
        let mine = people.path().join("eve.git");
        let launched = || {
            let asked = fixture.asked.lock().unwrap();
            asked.starts.len() + asked.resumes.len()
        };
        let answered = |count: usize| {
            kinds(&fixture, "c-n")
                .iter()
                .filter(|kind| **kind == AssistantEventKind::Completed)
                .count()
                >= count
        };
        let with_ops = || {
            let mut wanted = workspace(&mine);
            wanted.shared.insert(
                "ops".to_owned(),
                people.path().join("ops").to_string_lossy().into_owned(),
            );
            wanted
        };
        fixture
            .desk
            .handle(working("c-n", "first", with_ops()))
            .await;
        until(|| answered(1)).await;
        assert_eq!(launched(), 1);
        // The same again reaches it warm.
        fixture
            .desk
            .handle(working("c-n", "second", with_ops()))
            .await;
        until(|| answered(2)).await;
        assert_eq!(launched(), 1, "reached warm");
        // The person left `ops`: the harness that has `shared/ops/` starts again without it.
        let mut left = working("c-n", "third", workspace(&mine));
        left.groups = Some(vec!["gone".to_owned()]);
        fixture.desk.handle(left).await;
        until(|| launched() == 2).await;
        until(|| answered(3)).await;
        // A message with another token (the old one withdrawn) never reaches the old harness.
        let mut renewed = working("c-n", "fourth", workspace(&mine));
        renewed.groups = Some(vec!["gone".to_owned()]);
        renewed.mcp_token = "renewed-token-".repeat(4);
        fixture.desk.handle(renewed).await;
        until(|| launched() == 3).await;
        fixture.desk.close_all();
    }

    /// An overlay `eng` under `catalog` giving two skills, pinned as `ai6 overlay pin` prints
    /// it, with a `bin/` and a rule she must not get: the roster's agents file (her catalog) and
    /// the loadout document's overlay record.
    fn skills_catalog(catalog: &Path) -> (String, String) {
        use crate::station::overlays::testing::{overlay_dir, pin_of};
        let mut files: Vec<(String, String)> = Vec::new();
        for name in ["charts", "report-writer"] {
            files.push((
                format!("skills/{name}/SKILL.md"),
                format!(
                    "---\nname: {name}\ndescription: Makes {name}.\n---\n\nSee reference.md.\n"
                ),
            ));
            files.push((
                format!("skills/{name}/reference.md"),
                "How it is done.\n".to_owned(),
            ));
            files.push((
                format!("skills/{name}/scripts/run.py"),
                "print('done')\n".to_owned(),
            ));
        }
        // A skill that asks for tools of its own loads only with `skills_allow_tools`.
        files.push((
            "skills/risky/SKILL.md".to_owned(),
            "---\nname: risky\ndescription: Asks for tools.\nallowed-tools: Bash\n---\n\nDo.\n"
                .to_owned(),
        ));
        files.push(("bin/tool".to_owned(), "#!/bin/sh\n".to_owned()));
        files.push(("rules/r.md".to_owned(), "A rule.\n".to_owned()));
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        let dir = overlay_dir(catalog, "eng", &borrowed);
        let pin = pin_of(&dir);
        let agents =
            format!("{AGENTS}[assistant]\nskills = [\"eng/charts\", \"eng/report-writer\"]\n");
        let loadouts = format!("[overlay.eng]\npath = '{}'\npin = '{pin}'\n", dir.display());
        (agents, loadouts)
    }

    /// Removes the overlay store a test's Station made; its trees are read-only.
    fn release_overlays(fixture: &Fixture) {
        crate::station::overlays::testing::release_store(&fixture._root.path().join("state"));
    }

    #[tokio::test]
    async fn an_overlays_skill_is_installed_for_her_and_nothing_else_of_the_overlay() {
        let catalog = tempfile::tempdir().unwrap();
        let (agents, loadouts) = skills_catalog(catalog.path());
        let fixture = on_station_with(
            &agents,
            &loadouts,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        let given = AssistantJob {
            // Only what the job names is installed: report-writer is in the catalog and the
            // overlay, and is not asked for.
            skills: vec!["eng/charts".to_owned()],
            // Skills are given to a person.
            person_id: Some("eve".to_owned()),
            ..job("c-k", "Chart the week.")
        };
        fixture.desk.handle(given).await;
        until(|| kinds(&fixture, "c-k").contains(&AssistantEventKind::Completed)).await;

        let start = fixture.asked.lock().unwrap().starts[0].clone();
        let mode = start.assistant.clone().unwrap();
        let area = Path::new(&start.working_directory);
        let plugin = area.join(".claude");
        assert_eq!(mode.skills, ["charts"]);
        assert_eq!(
            mode.skills_dir.as_deref(),
            Some(plugin.to_string_lossy().as_ref())
        );
        assert!(!mode.skill_commands);
        let installed = plugin.join("skills").join("charts");
        for file in ["SKILL.md", "reference.md", "scripts/run.py"] {
            assert!(installed.join(file).is_file(), "{file}");
        }
        assert_eq!(
            crate::ProjectManifest::read_tree(&installed)
                .unwrap()
                .digest(),
            crate::ProjectManifest::read_tree(&catalog.path().join("eng/skills/charts"))
                .unwrap()
                .digest(),
            "the copy is the overlay's skill"
        );
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(plugin.join(".claude-plugin").join("plugin.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["name"], "ai6");
        assert!(!plugin.join("skills").join("report-writer").exists());
        // The overlay's programs and rules are never hers: not in her plugin, not on her PATH.
        assert!(!plugin.join("bin").exists() && !plugin.join("rules").exists());
        assert!(!area.join("bin").exists());

        // A skill the Station's own catalog lacks is refused, and nothing starts.
        let unknown = AssistantJob {
            skills: vec!["eng/lockpicking".to_owned()],
            person_id: Some("eve".to_owned()),
            ..job("c-u", "Open it.")
        };
        fixture.desk.handle(unknown).await;
        assert_eq!(kinds(&fixture, "c-u"), [AssistantEventKind::Rejected]);
        let reason = events(&fixture, "c-u")[0].text.clone().unwrap();
        assert!(reason.contains("\"eng/lockpicking\""), "{reason}");
        assert_eq!(fixture.asked.lock().unwrap().starts.len(), 1);

        // Without skills she starts as before: no Skill tool, no plugin directory.
        fixture.desk.handle(job("c-n", "Hello.")).await;
        until(|| kinds(&fixture, "c-n").contains(&AssistantEventKind::Completed)).await;
        let start = fixture.asked.lock().unwrap().starts[1].clone();
        let mode = start.assistant.unwrap();
        assert!(mode.skills.is_empty() && mode.skills_dir.is_none());
        assert!(!Path::new(&start.working_directory).join(".claude").exists());
        fixture.desk.close_all();
        release_overlays(&fixture);
    }

    #[tokio::test]
    async fn an_overlay_that_does_not_match_its_pin_or_lacks_the_skill_is_left_out_and_reported() {
        use crate::directorates::registry::logbook::StationFindingKind;

        let catalog = tempfile::tempdir().unwrap();
        let (agents, loadouts) = skills_catalog(catalog.path());
        // A skill the catalog names that the overlay does not have.
        let agents = format!("{agents}\n").replace(
            "\"eng/report-writer\"]",
            "\"eng/report-writer\", \"eng/absent\", \"eng/risky\"]",
        );
        let fixture = on_station_with(
            &agents,
            &loadouts,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        let given = |conversation: &str| AssistantJob {
            skills: vec![
                "eng/charts".to_owned(),
                "eng/absent".to_owned(),
                "eng/risky".to_owned(),
            ],
            person_id: Some("eve".to_owned()),
            ..job(conversation, "Chart the week.")
        };
        fixture.desk.handle(given("c-a")).await;
        until(|| kinds(&fixture, "c-a").contains(&AssistantEventKind::Completed)).await;
        let mode = fixture.asked.lock().unwrap().starts[0]
            .assistant
            .clone()
            .unwrap();
        assert_eq!(
            mode.skills,
            ["charts"],
            "the skill the overlay lacks is out"
        );
        let logged = fixture.logged.lock().unwrap().clone();
        assert!(
            logged
                .iter()
                .any(|line| line.starts_with("assistant skill eng/absent was not installed")),
            "{logged:?}"
        );
        fixture.desk.close_all();

        // One byte of the overlay changes after the pin: no skill of it is installed.
        std::fs::write(
            catalog
                .path()
                .join("eng/skills/report-writer")
                .join("reference.md"),
            "How it is done!\n",
        )
        .unwrap();
        // The store is emptied, so the next fetch reads the changed source.
        crate::station::overlays::testing::release_store(&fixture._root.path().join("state"));
        fixture.desk.handle(given("c-b")).await;
        until(|| kinds(&fixture, "c-b").contains(&AssistantEventKind::Completed)).await;
        let mode = fixture.asked.lock().unwrap().starts[1]
            .assistant
            .clone()
            .unwrap();
        assert!(mode.skills.is_empty(), "{mode:?}");
        let logged = fixture.logged.lock().unwrap().clone();
        assert!(
            logged.iter().any(|line| line
                .starts_with("assistant skill eng/charts was not installed")
                && line.contains("not its pin")),
            "{logged:?}"
        );
        let logbook = fixture.desk.state.intake.logbook("test").unwrap();
        let finding = &logbook.last().unwrap().findings[0];
        assert_eq!(finding.kind, StationFindingKind::Provider);
        let notices: Vec<String> = events(&fixture, "c-b")
            .into_iter()
            .filter(|event| event.kind == AssistantEventKind::Notice)
            .filter_map(|event| event.text)
            .collect();
        assert!(
            notices
                .iter()
                .any(|notice| notice.contains("\"eng/charts\"")),
            "{notices:?}"
        );
        fixture.desk.close_all();
        release_overlays(&fixture);
    }

    #[tokio::test]
    async fn a_harness_that_cannot_keep_to_her_skills_gets_none_and_she_is_told() {
        let catalog = tempfile::tempdir().unwrap();
        let (agents, loadouts) = skills_catalog(catalog.path());
        let fixture = on_station_with(
            &agents,
            &loadouts,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        *fixture.no_skills.lock().unwrap() = Some("it keeps no list of skills".to_owned());
        let given = AssistantJob {
            skills: vec!["eng/charts".to_owned()],
            person_id: Some("eve".to_owned()),
            ..job("c-ns", "Chart the week.")
        };
        fixture.desk.handle(given).await;
        until(|| kinds(&fixture, "c-ns").contains(&AssistantEventKind::Completed)).await;
        let start = fixture.asked.lock().unwrap().starts[0].clone();
        let mode = start.assistant.clone().unwrap();
        assert!(
            mode.skills.is_empty() && mode.skills_dir.is_none(),
            "{mode:?}"
        );
        assert!(!Path::new(&start.working_directory).join(".claude").exists());
        assert!(
            start.initial_context.iter().any(|line| line.starts_with(
                "Skills are unavailable in this conversation (it \
                                               keeps no list of skills)"
            )),
            "{:?}",
            start.initial_context
        );
        let logged = fixture.logged.lock().unwrap().clone();
        assert!(
            logged.iter().any(|line| line.ends_with(
                "skills are unavailable with handler \"mock-assistant\": it keeps no list of \
                 skills"
            )),
            "{logged:?}"
        );
        fixture.desk.close_all();
        release_overlays(&fixture);
    }

    #[tokio::test]
    async fn a_skill_the_stations_tables_leave_out_is_refused_and_a_changed_list_restarts_her() {
        let catalog = tempfile::tempdir().unwrap();
        let (agents, loadouts) = skills_catalog(catalog.path());
        let agents = format!("{agents}[assistant.group.contractors]\nskills = ['eng/charts']\n");
        let fixture = on_station_with(
            &agents,
            &loadouts,
            Ok(false),
            true,
            IDLE,
            Script::Answers,
            Script::Answers,
        );
        let given = |conversation: &str, message: &str, skills: &[&str]| AssistantJob {
            skills: skills.iter().map(|name| (*name).to_owned()).collect(),
            person_id: Some("eve".to_owned()),
            groups: Some(vec!["contractors".to_owned()]),
            ..job(conversation, message)
        };

        // The gateway gave a contractor a skill the Station's group table leaves out.
        fixture
            .desk
            .handle(given("c-w", "Write it up.", &["eng/report-writer"]))
            .await;
        assert_eq!(kinds(&fixture, "c-w"), [AssistantEventKind::Rejected]);
        let reason = events(&fixture, "c-w")[0].text.clone().unwrap();
        assert!(reason.contains("\"eng/report-writer\""), "{reason}");

        // With no group list the Station cannot apply the table: refused, not skipped.
        let unresolved = AssistantJob {
            groups: None,
            images: Vec::new(),
            ..given("c-v", "Chart it.", &["eng/charts"])
        };
        fixture.desk.handle(unresolved).await;
        assert_eq!(kinds(&fixture, "c-v"), [AssistantEventKind::Rejected]);
        let reason = events(&fixture, "c-v")[0].text.clone().unwrap();
        assert!(reason.contains("directory group"), "{reason}");

        // No person, no skills.
        let anonymous = AssistantJob {
            person_id: None,
            groups: None,
            images: Vec::new(),
            ..given("c-z", "Chart it.", &["eng/charts"])
        };
        fixture.desk.handle(anonymous).await;
        assert_eq!(kinds(&fixture, "c-z"), [AssistantEventKind::Rejected]);
        assert!(fixture.asked.lock().unwrap().starts.is_empty());

        // A skill it gives starts her with it; the next message without it restarts her.
        fixture
            .desk
            .handle(given("c-c", "first", &["eng/charts"]))
            .await;
        until(|| kinds(&fixture, "c-c").contains(&AssistantEventKind::Completed)).await;
        let mode = fixture.asked.lock().unwrap().starts[0]
            .assistant
            .clone()
            .unwrap();
        assert_eq!(mode.skills, ["charts"]);
        fixture.desk.handle(given("c-c", "second", &[])).await;
        until(|| {
            let asked = fixture.asked.lock().unwrap();
            asked.starts.len() > 1 || !asked.resumes.is_empty()
        })
        .await;
        let asked = fixture.asked.lock().unwrap();
        let mode = asked
            .resumes
            .first()
            .and_then(|resume| resume.assistant.clone())
            .or_else(|| {
                asked
                    .starts
                    .get(1)
                    .and_then(|start| start.assistant.clone())
            })
            .unwrap();
        assert!(mode.skills.is_empty(), "restarted without the skill");
        drop(asked);
        fixture.desk.close_all();
        release_overlays(&fixture);
    }
}
