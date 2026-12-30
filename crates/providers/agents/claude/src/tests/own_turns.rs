//! A turn Claude Code begins by itself (the end of a background task, what a resume left unfinished) while a message
//! waits: it ends nothing of the Run's, and what it said and spent is told.

use super::*;

const ASKED: &str = "do the work";

/// A Run whose Claude Code is in a turn of its own when `ASKED` reaches it, resumed or started.
fn in_its_own_turn(kind: &str, resumed: bool) -> Object<dyn AgentSession> {
    let run_id = RunId::try_new(format!("claude-own-turn-{kind}")).unwrap();
    let environment = BTreeMap::from([
        ("CLAUDE_FIXTURE_RUN_ID".to_owned(), run_id.to_string()),
        ("CLAUDE_FIXTURE_OWN_TURN".to_owned(), kind.to_owned()),
    ]);
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-process-fixture".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let working_directory = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let terminal = ProcessTerminal::new().into_object();
    if resumed {
        return handler
            .resume(
                AgentResume {
                    clearance: "field".to_owned(),
                    mission_id: "mission-own-turn".parse().unwrap(),
                    run_id,
                    message: Some(ASKED.to_owned()),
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
                terminal,
            )
            .unwrap();
    }
    handler
        .start(
            AgentStart {
                mission_id: "mission-own-turn".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: ASKED.to_owned(),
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
                cache_lifetime: Default::default(),
            },
            terminal,
        )
        .unwrap()
}

#[test]
fn a_turn_claude_code_began_by_itself_does_not_complete_the_run() {
    for (kind, resumed) in [("words", true), ("empty", true), ("words", false)] {
        let run = in_its_own_turn(kind, resumed);
        let events = read_to_completion(&run);
        run.close().unwrap();
        let end = events.last().unwrap();
        assert_eq!(
            end.text.as_deref(),
            Some(ASKED),
            "{kind}: the turn that ends is the one asked for: {events:?}"
        );
        let own = events
            .iter()
            .find(|event| event.kind == ai6::OWN_TURN_EVENT)
            .unwrap_or_else(|| panic!("{kind}: its own turn is told: {events:?}"));
        let spent = own
            .report
            .as_ref()
            .and_then(|report| report.spend.as_ref())
            .expect("what it spent is counted");
        assert_eq!((spent.input, spent.output), (3, 4), "{kind}");
        assert_eq!(
            events
                .iter()
                .any(|event| event.kind == "text" && event.text.as_deref() == Some(OWN_WORDS)),
            kind == "words",
            "what it said stays among the Run's events: {events:?}"
        );
    }
}

#[test]
fn an_error_of_claude_codes_own_turn_does_not_fail_the_run() {
    let run = in_its_own_turn("error", true);
    let events = read_to_completion(&run);
    run.close().unwrap();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event.kind.as_str(), "failed" | LIMIT_EVENT)),
        "{events:?}"
    );
    let own = events
        .iter()
        .find(|event| event.kind == ai6::OWN_TURN_EVENT)
        .expect("the error is told");
    assert_eq!(own.text.as_deref(), Some("the model did not answer"));
    assert_eq!(events.last().unwrap().text.as_deref(), Some(ASKED));
}

/// A message taken back before Claude Code started it gets no `result` of its own, and the one of the turn before it
/// ends nothing: the turn's end is told all the same.
#[test]
fn a_message_stopped_behind_claude_codes_own_turn_ends_as_cancelled() {
    let run = in_its_own_turn("stopped", true);
    read_to(&run, "text");
    run.interrupt().unwrap();
    let events = read_to(&run, ai6::CANCELLED_EVENT);
    run.close().unwrap();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event.kind.as_str(), "completed" | "failed")),
        "{events:?}"
    );
}
