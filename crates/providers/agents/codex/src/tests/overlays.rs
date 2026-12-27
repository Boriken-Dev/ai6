//! An Operation's overlay skills, developer instructions and loadout servers.

use super::*;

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
            applied
                .iter()
                .any(|argument| argument.starts_with("mcp_servers.files.startup_timeout_sec=5")),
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
