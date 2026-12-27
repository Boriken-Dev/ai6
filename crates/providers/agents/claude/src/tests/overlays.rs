//! An Operation's overlay skills, hooks and loadout servers.

use super::*;

fn mission_argv(overlays: &RunOverlays, commands: bool) -> Vec<String> {
    let mut argv = Vec::new();
    add_settings(
        &mut argv,
        &cable_environment(),
        "wd",
        Mode {
            project_settings: false,
            project_mcp: false,
            answer_only: false,
            commands,
            reads_only: false,
            web: &RunNetwork::default(),
        },
        &ClaudeSettings::default(),
        None,
        overlays,
    )
    .unwrap();
    argv
}

/// Measured with Claude Code 2.1.318 against a loopback stand-in for the API: under these flags
/// the plugin's skills were listed in the request and launched, at `field` and at `desk`.
#[test]
fn a_missions_overlay_skills_load_from_the_plugin_directory_under_its_rules() {
    let overlays = RunOverlays {
        roots: vec!["/store/tools".to_owned()],
        skills: vec![overlay_skill("review", true), overlay_skill("audit", false)],
        plugin_dir: Some("/store/plugin".to_owned()),
        ..RunOverlays::default()
    };
    for commands in [true, false] {
        let argv = mission_argv(&overlays, commands);
        let (offered, _, allowed) = field_flags(&argv);
        assert!(offered.split(',').any(|tool| tool == "Skill"), "{offered}");
        assert!(allowed.contains("Skill(ai6:review)"), "{allowed}");
        assert!(
            !allowed.contains("audit"),
            "a routed skill is no rule: {allowed}"
        );
        assert_eq!(
            flag(&argv, "--plugin-dir").as_deref(),
            Some("/store/plugin")
        );
        let settings = settings_of(&argv).unwrap();
        assert_eq!(settings["disableSkillShellExecution"], json!(true));
        assert!(settings["hooks"]["PreToolUse"].is_array(), "the gate stays");
    }
    // What it does not load itself is named in its context.
    let context = overlays.routed_context(&["standing".to_owned()], true);
    assert_eq!(context.len(), 2);
    assert!(
        context[1].contains("/store/tools/skills/audit/SKILL.md"),
        "{context:?}"
    );
    assert!(!context[1].contains("review"), "{context:?}");
}

fn overlay_hook(event: &str, refuse: bool) -> ai6::RunHook {
    ai6::RunHook {
        overlay: "guard".to_owned(),
        event: event.to_owned(),
        argv: vec!["sh".to_owned(), "/store/guard/hook.sh".to_owned()],
        root: "/store/guard".to_owned(),
        state: "/state/guard".to_owned(),
        session: "run-1".to_owned(),
        select: None,
        sets: Vec::new(),
        timeout: 7,
        refuse,
    }
}

/// Each Claude Code event gets one entry running `ai6 overlay-hook` with that event's hooks,
/// beside the green ink gate's, never in place of it.
#[test]
fn a_missions_overlay_hooks_are_claude_code_hooks_beside_the_green_ink_gate() {
    let overlays = RunOverlays {
        hooks: vec![
            overlay_hook("pre-tool", true),
            overlay_hook("session-start", false),
            overlay_hook("pre-tool", false),
            overlay_hook("cd", false),
        ],
        ..RunOverlays::default()
    };
    let argv = mission_argv(&overlays, true);
    let settings = settings_of(&argv).unwrap();
    assert_eq!(settings["disableAllHooks"], json!(false));
    let pre_tool = settings["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(
        pre_tool.len(),
        2,
        "the gate and the overlays': {pre_tool:?}"
    );
    assert_eq!(
        pre_tool[0]["matcher"], "Bash|PowerShell",
        "the gate is first"
    );
    let entry = &pre_tool[1];
    assert_eq!(entry["matcher"], "*");
    let command = &entry["hooks"][0];
    assert_eq!(command["onFailure"], "block", "a guard fails closed");
    assert_eq!(command["timeout"], 7 + 7 + 5);
    let args: Vec<&str> = command["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    assert_eq!(
        &args[..4],
        ["overlay-hook", "--harness", "claude-code", "--hooks"]
    );
    let hooks: Vec<ai6::RunHook> = serde_json::from_str(args[4]).unwrap();
    assert_eq!(hooks.len(), 2);
    assert!(hooks.iter().all(|hook| hook.event == "pre-tool"));
    let start = &settings["hooks"]["SessionStart"][0]["hooks"][0];
    assert!(start.get("onFailure").is_none());
    assert!(
        settings["hooks"]["SessionStart"][0]
            .get("matcher")
            .is_none()
    );
    assert!(
        settings["hooks"].get("CwdChanged").is_none(),
        "an event Claude Code has no hook for is not invented"
    );
}

#[test]
fn a_mission_with_no_overlay_hook_has_only_the_gate() {
    let argv = mission_argv(&RunOverlays::default(), true);
    let settings = settings_of(&argv).unwrap();
    assert_eq!(settings["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
    assert!(settings["hooks"].get("SessionStart").is_none());
}

#[test]
fn a_mission_with_no_overlay_skill_is_offered_no_skill_tool() {
    for overlays in [
        RunOverlays::default(),
        RunOverlays {
            roots: vec!["/store/tools".to_owned()],
            skills: vec![overlay_skill("audit", false)],
            plugin_dir: None,
            ..RunOverlays::default()
        },
    ] {
        let argv = mission_argv(&overlays, true);
        let (offered, _, allowed) = field_flags(&argv);
        assert!(!offered.contains("Skill"), "{offered}");
        assert!(!allowed.contains("Skill"), "{allowed}");
        assert_eq!(flag(&argv, "--plugin-dir"), None);
        assert_eq!(
            settings_of(&argv).unwrap()["disableSkillShellExecution"],
            Value::Null
        );
    }
}

/// The flags Claude Code was launched with for a start with `loadout`, or why it was refused.
fn launched_with(
    loadout: ai6::RunLoadout,
    clearance: &str,
    environment: BTreeMap<String, String>,
) -> Result<Vec<String>, ProviderError> {
    let spec = Arc::new(Mutex::new(None));
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-test".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let mut request = start_request("", None);
    request.loadout = loadout;
    request.clearance = clearance.to_owned();
    request.environment = environment;
    handler.start(
        request,
        HeldTerminal {
            spec: spec.clone(),
            input: Vec::new(),
            writes: Arc::default(),
            hold: Arc::new(AtomicBool::new(true)),
        }
        .into_object(),
    )?;
    let argv = spec.lock().unwrap().clone().unwrap().argv;
    Ok(argv)
}

#[test]
fn a_missions_loadout_server_is_started_allowed_and_kept_from_its_denied_tools() {
    let loadout = ai6::RunLoadout {
        mcp_servers: vec![files_server(&["delete"])],
        ..ai6::RunLoadout::default()
    };
    let argv = launched_with(loadout, "field", BTreeMap::new()).unwrap();
    let config: Value = serde_json::from_str(&flag(&argv, "--mcp-config").unwrap()).unwrap();
    assert_eq!(config["mcpServers"]["files"]["command"], "mcp-files");
    assert_eq!(config["mcpServers"]["files"]["args"][0], "/work");
    let (_, denied, allowed) = field_flags(&argv);
    assert!(
        allowed.split(',').any(|rule| rule == "mcp__files"),
        "{allowed}"
    );
    assert!(
        denied.split(',').any(|rule| rule == "mcp__files__delete"),
        "{denied}"
    );
    // The positive control: with no loadout there is neither.
    let argv = launched_with(ai6::RunLoadout::default(), "field", BTreeMap::new()).unwrap();
    assert_eq!(flag(&argv, "--mcp-config"), None);
}

#[test]
fn a_loadout_server_on_a_run_that_works_through_a_theater_is_refused_with_the_reason() {
    let loadout = ai6::RunLoadout {
        mcp_servers: vec![files_server(&[])],
        ..ai6::RunLoadout::default()
    };
    let environment = BTreeMap::from([
        (
            "AI6_THEATER_MCP_URL".to_owned(),
            "http://127.0.0.1:1/mcp".to_owned(),
        ),
        ("AI6_THEATER_MCP_TOKEN".to_owned(), "t".to_owned()),
    ]);
    let Err(error) = launched_with(loadout, "field", environment) else {
        panic!("the server would start on the Station");
    };
    assert!(error.to_string().contains("Theater"), "{error}");
}

#[test]
fn a_loadout_handed_to_a_run_that_reads_only_is_refused_not_dropped() {
    let loadout = ai6::RunLoadout {
        mcp_servers: vec![files_server(&[])],
        ..ai6::RunLoadout::default()
    };
    assert!(launched_with(loadout, ai6::READ_CLEARANCE, BTreeMap::new()).is_err());
}
