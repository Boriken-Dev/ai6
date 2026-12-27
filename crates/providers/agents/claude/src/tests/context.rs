//! The context file: what is stable, what is the Run's own, and how a resume carries them.

use super::*;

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
