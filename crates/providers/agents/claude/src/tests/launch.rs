//! What a Run's harness is launched with: cache lifetime, options, network and environment.

use super::*;

/// The environment Claude Code is started with for each lifetime the Station can ask for:
/// `short` and `long` set both lifetime variables, `off` disables the cache, `default` sets
/// none of them, and a value the Agent's own environment holds is kept.
#[test]
fn a_runs_launch_environment_carries_the_cache_lifetime_it_asked_for() {
    fn env_of(spec: &Spec) -> BTreeMap<String, String> {
        spec.env.clone().unwrap_or_default().into_iter().collect()
    }
    let ttl = |env: &BTreeMap<String, String>| {
        (
            env.get("CLAUDE_CODE_PROMPT_CACHE_TTL").cloned(),
            env.get("CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL").cloned(),
            env.get("DISABLE_PROMPT_CACHING").cloned(),
        )
    };
    let launch = |lifetime: CacheLifetime, own: &[(&str, &str)], resume: bool| {
        let terminal = ProcessTerminal::new();
        let run_id = RunId::try_new("claude-cache-session").unwrap();
        let mut environment =
            BTreeMap::from([("CLAUDE_FIXTURE_RUN_ID".to_owned(), run_id.to_string())]);
        for (name, value) in own {
            environment.insert((*name).to_owned(), (*value).to_owned());
        }
        let handler = ClaudeHandler::try_from(ClaudeConfig {
            executable: "claude-process-fixture".to_owned(),
            ..ClaudeConfig::default()
        })
        .unwrap();
        let working_directory = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let run = if resume {
            handler.resume(
                AgentResume {
                    mission_id: "mission-cache".parse().unwrap(),
                    run_id,
                    message: Some("again".to_owned()),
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
                    initial_context: Vec::new(),
                    overlays: Default::default(),
                    loadout: Default::default(),
                    web: Default::default(),
                    cache_lifetime: lifetime,
                },
                terminal.clone().into_object(),
            )
        } else {
            handler.start(
                AgentStart {
                    mission_id: "mission-cache".parse().unwrap(),
                    agent_id: "007".to_owned(),
                    prompt: "work".to_owned(),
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
                    cache_lifetime: lifetime,
                },
                terminal.clone().into_object(),
            )
        }
        .unwrap();
        run.close().unwrap();
        let specs = terminal.specs.lock().unwrap();
        env_of(&specs[0])
    };
    let five = Some("5m".to_owned());
    let hour = Some("1h".to_owned());
    assert_eq!(
        ttl(&launch(CacheLifetime::Short, &[], false)),
        (five.clone(), five.clone(), None),
        "a Mission, a Sleeper window and a review ask for the short cache"
    );
    assert_eq!(
        ttl(&launch(CacheLifetime::Long, &[], true)),
        (hour.clone(), hour.clone(), None),
        "a resumed Run asks again"
    );
    assert_eq!(
        ttl(&launch(CacheLifetime::Off, &[], false)),
        (None, None, Some("1".to_owned()))
    );
    assert_eq!(
        ttl(&launch(CacheLifetime::Default, &[], false)),
        (None, None, None),
        "the harness's own choice: nothing is set"
    );
    assert_eq!(
        ttl(&launch(
            CacheLifetime::Short,
            &[("CLAUDE_CODE_PROMPT_CACHE_TTL", "1h")],
            false
        )),
        (hour, five, None),
        "the Agent's own environment wins"
    );
}

/// Moneypenny's harness is started with the long cache, as the Station asks for her.
#[test]
fn an_assistants_launch_environment_carries_the_long_cache() {
    let terminal = ProcessTerminal::new();
    let handler = ClaudeHandler::try_from(ClaudeConfig {
        executable: "claude-assistant-fixture".to_owned(),
        ..ClaudeConfig::default()
    })
    .unwrap();
    let started = handler
        .start(
            AgentStart {
                mission_id: "assistant-conversation".parse().unwrap(),
                agent_id: "moneypenny".to_owned(),
                prompt: "Which Stations are busy?".to_owned(),
                initial_context: vec!["You are Moneypenny.".to_owned()],
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                clearance: "desk".to_owned(),
                environment: assistant_environment(),
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: true,
                project_mcp: true,
                answer_only: false,
                assistant: Some(AssistantMode::moneypenny()),
                overlays: Default::default(),
                loadout: Default::default(),
                web: Default::default(),
                ledger: None,
                cache_lifetime: CacheLifetime::Long,
            },
            terminal.clone().into_object(),
        )
        .unwrap();
    read_to_completion(&started);
    started.close().unwrap();
    let specs = terminal.specs.lock().unwrap();
    let env: BTreeMap<String, String> = specs[0]
        .env
        .clone()
        .unwrap_or_default()
        .into_iter()
        .collect();
    for name in [
        "CLAUDE_CODE_PROMPT_CACHE_TTL",
        "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL",
    ] {
        assert_eq!(env.get(name).map(String::as_str), Some("1h"), "{name}");
    }
}

/// Each kind of Run is launched with the lifetime the `cache` record's defaults give its kind:
/// a Mission, a Sleeper window and a review the 5-minute cache, Moneypenny the 1-hour one. One
/// `ARGV_DUMP` line per kind carries the command line and environment Claude Code gets (secrets
/// redacted), so a stand-in capture can start the same program and read what it writes.
#[test]
fn each_kind_of_run_launches_with_the_cache_lifetime_its_kind_asks_for() {
    use ai6::directorates::m::cache::{CacheKind, CacheRecord};
    let record = CacheRecord::default();
    let kinds: [(&str, CacheKind, bool, bool, &str); 5] = [
        ("mission", CacheKind::Mission, false, false, "5m"),
        ("sleeper", CacheKind::Sleeper, false, false, "5m"),
        ("review", CacheKind::Review, true, false, "5m"),
        ("assistant", CacheKind::Assistant, false, true, "1h"),
        ("charge-events-only", CacheKind::Charge, false, false, "5m"),
    ];
    for (name, kind, answer_only, assistant, ttl) in kinds {
        let lifetime = record.lifetime(kind, None);
        let (executable, mut environment) = if assistant {
            ("claude-assistant-fixture", assistant_environment())
        } else {
            ("claude-field-fixture", cable_environment())
        };
        environment.insert("CLAUDE_FIXTURE_RUN_ID".to_owned(), format!("dump-{name}"));
        let terminal = ProcessTerminal::new();
        let handler = ClaudeHandler::try_from(ClaudeConfig {
            executable: executable.to_owned(),
            ..ClaudeConfig::default()
        })
        .unwrap();
        let started = handler
            .start(
                AgentStart {
                    mission_id: "mission-dump".parse().unwrap(),
                    agent_id: "007".to_owned(),
                    prompt: "work".to_owned(),
                    initial_context: vec!["CONTEXT".to_owned()],
                    working_directory: std::env::current_dir()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    clearance: if assistant { "desk" } else { "field" }.to_owned(),
                    environment,
                    model: None,
                    effort: None,
                    max_cost_micro_usd: None,
                    project_settings: false,
                    project_mcp: false,
                    answer_only,
                    assistant: assistant.then(AssistantMode::moneypenny),
                    overlays: Default::default(),
                    loadout: Default::default(),
                    web: Default::default(),
                    ledger: None,
                    cache_lifetime: lifetime,
                },
                terminal.clone().into_object(),
            )
            .unwrap();
        read_to_completion(&started);
        started.close().unwrap();
        let specs = terminal.specs.lock().unwrap();
        let spec = &specs[0];
        let environment: BTreeMap<String, String> = spec
            .env
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|(name, value)| {
                let secret = name.contains("TOKEN") || name.contains("KEY");
                (name, if secret { "redacted".to_owned() } else { value })
            })
            .collect();
        for variable in [
            "CLAUDE_CODE_PROMPT_CACHE_TTL",
            "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL",
        ] {
            assert_eq!(
                environment.get(variable).map(String::as_str),
                Some(ttl),
                "{name}: {variable}"
            );
        }
        println!(
            "ARGV_DUMP {}",
            json!({"kind": name, "argv": spec.argv, "env": environment})
        );
    }
}

/// A model, effort or context starting with `-` stays the value of its own option.
#[test]
fn launch_option_values_are_never_read_as_options() {
    let mut argv = Vec::new();
    add_launch_options(
        &mut argv,
        Some("--dangerously-skip-permissions"),
        Some("-p"),
    );
    assert_eq!(
        argv,
        ["--model=--dangerously-skip-permissions", "--effort=-p"]
    );
}

/// Her default network is `denied`: no web tool is offered, and the harness says it can be
/// kept to AI6's tools.
#[test]
fn her_default_network_offers_no_web_tool() {
    let mode = AssistantMode::moneypenny();
    assert_eq!(mode.network.policy, ai6::NetworkPolicy::Denied);
    let tools = offered_tools(&mode);
    assert!(
        !tools.contains(&"WebFetch") && !tools.contains(&"WebSearch"),
        "{tools:?}"
    );
    let handler = ClaudeHandler::try_from(ClaudeConfig::default()).unwrap();
    assert_eq!(handler.assistant_network().unwrap(), None);
}

/// An assistant's harness makes no connection but the model's and its MCP servers': the
/// nonessential-traffic switch is set, an operator's own value for it wins, and a Run that
/// is not an assistant keeps Claude Code's default.
#[test]
fn an_assistants_harness_turns_off_nonessential_traffic() {
    let mode = AssistantMode::moneypenny();
    let plain = BTreeMap::new();
    let set = harness_environment(&plain, true, Some(&mode));
    assert_eq!(
        set.get(DISABLE_NONESSENTIAL_TRAFFIC_ENV)
            .map(String::as_str),
        Some("1")
    );
    let mut own = BTreeMap::new();
    own.insert(DISABLE_NONESSENTIAL_TRAFFIC_ENV.to_owned(), String::new());
    assert_eq!(
        harness_environment(&own, true, Some(&mode))
            .get(DISABLE_NONESSENTIAL_TRAFFIC_ENV)
            .map(String::as_str),
        Some("")
    );
    assert_eq!(
        harness_environment(&plain, false, None).get(DISABLE_NONESSENTIAL_TRAFFIC_ENV),
        None
    );
    assert_eq!(
        harness_environment(&plain, true, None).get(DISABLE_NONESSENTIAL_TRAFFIC_ENV),
        None
    );
}
