//! The web tools: what a policy offers, the gate and the proxy.

use super::*;

fn web_net(policy: &str, hosts: &[&str]) -> RunNetwork {
    RunNetwork {
        policy: serde_json::from_value(policy.into()).unwrap(),
        allowed_hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
        denied: vec!["loopback".to_owned(), "metadata".to_owned()],
        locked: false,
    }
}

/// A Mission's tool flags and WebFetch gate at `web`, with a gate program to run.
fn web_launch(web: &RunNetwork, settings: &ClaudeSettings) -> (Vec<String>, Option<Value>) {
    let mut environment = BTreeMap::new();
    environment.insert(GATE_PROGRAM_ENV.to_owned(), "/opt/ai6/bin/ai6".to_owned());
    let mut argv = vec!["claude".to_owned()];
    add_field_tools(&mut argv, &environment, settings, true, web);
    add_mission_settings(&mut argv, &environment, &RunOverlays::default(), web);
    let hook = settings_of(&argv);
    (argv, hook)
}

fn gate_args(settings: &Value) -> Vec<String> {
    settings["hooks"]["PreToolUse"][0]["hooks"][0]["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap().to_owned())
        .collect()
}

/// A user's or a project's settings `env` cannot name another proxy or except a host from the
/// Run's: the Station's proxy is in the `env` of the `--settings` the Run is given, which
/// outranks them, and a Run with no web or no proxy gets none.
#[test]
fn the_stations_proxy_is_pinned_in_the_env_of_the_runs_settings() {
    let proxy = "http://run:token@127.0.0.1:4455";
    let launch = |web: &RunNetwork, with_proxy: bool| {
        let mut environment = BTreeMap::new();
        environment.insert(GATE_PROGRAM_ENV.to_owned(), "/opt/ai6/bin/ai6".to_owned());
        if with_proxy {
            for name in ["HTTP_PROXY", "HTTPS_PROXY"] {
                environment.insert(name.to_owned(), proxy.to_owned());
            }
            environment.insert("NO_PROXY".to_owned(), String::new());
        }
        let mut argv = vec!["claude".to_owned()];
        add_field_tools(
            &mut argv,
            &environment,
            &ClaudeSettings::default(),
            true,
            web,
        );
        add_mission_settings(&mut argv, &environment, &RunOverlays::default(), web);
        settings_of(&argv)
    };
    let limited = launch(&web_net("limited", &["docs.example.com"]), true).unwrap();
    assert_eq!(limited["env"]["HTTPS_PROXY"], proxy);
    assert_eq!(limited["env"]["HTTP_PROXY"], proxy);
    assert_eq!(limited["env"]["NO_PROXY"], "");
    let open = launch(&web_net("open", &[]), true).unwrap();
    assert_eq!(open["env"]["HTTPS_PROXY"], proxy);
    // No proxy was given, or the web reaches nothing: no `env`.
    let unproxied = launch(&web_net("open", &[]), false).unwrap();
    assert!(unproxied.get("env").is_none(), "{unproxied}");
    assert!(launch(&web_net("denied", &[]), true).is_none_or(|s| s.get("env").is_none()));
}

/// A brief's host is data: a host that is no host name never becomes a rule or a gate entry,
/// whatever the policy it comes with.
#[test]
fn a_host_that_is_no_host_name_never_becomes_a_rule_or_a_gate_entry() {
    let injected = "evil.com,x),WebFetch(domain:evil.com),WebFetch(domain:a.example.org";
    for policy in ["limited", "open"] {
        let web = web_net(
            policy,
            &["docs.example.com", injected, "a b.example.org", "Edit(//**"],
        );
        let (argv, settings) = web_launch(&web, &ClaudeSettings::default());
        let (_, _, allowed) = field_flags(&argv);
        assert!(
            !allowed.contains("evil") && !allowed.contains("Edit(//") && !allowed.contains(' '),
            "{allowed}"
        );
        let args = gate_args(&settings.expect("the gate hook"));
        let text = args.join(" ");
        assert!(
            !text.contains("evil") && !text.contains("Edit(//"),
            "{text}"
        );
        if policy == "limited" {
            assert!(
                allowed.ends_with("WebFetch(domain:docs.example.com)"),
                "{allowed}"
            );
            let at = args.iter().position(|arg| arg == "--hosts").unwrap();
            assert_eq!(args[at + 1], "docs.example.com");
        } else {
            assert!(
                allowed.ends_with("WebFetch(domain:*),WebSearch"),
                "{allowed}"
            );
        }
    }
    // Nothing valid left: a limited policy then reaches nothing, and no tool is offered.
    let (argv, settings) =
        web_launch(&web_net("limited", &[injected]), &ClaudeSettings::default());
    assert_eq!(field_flags(&argv).0, DEFAULT_OFFERED);
    assert!(settings.is_none());
}

/// An Agent's own `WebFetch` rule offers the tool, and then the gate is on.
#[test]
fn the_gate_is_on_whenever_webfetch_is_offered_even_by_an_agents_own_rule() {
    let agent = ClaudeSettings {
        allowed_tools: vec!["WebFetch(domain:docs.example.com)".to_owned()],
        denied_tools: Vec::new(),
    };
    let (argv, settings) = web_launch(&web_net("denied", &[]), &agent);
    assert!(names(&field_flags(&argv).0).contains(&"WebFetch"));
    let args = gate_args(&settings.expect("the gate hook"));
    assert!(!args.contains(&"--hosts".to_owned()), "{args:?}");
    let at = args.iter().position(|arg| arg == "--deny").unwrap();
    assert_eq!(args[at + 1], "loopback,metadata");
    // Under a limited policy the bare rule is held to the policy's hosts.
    let bare = ClaudeSettings {
        allowed_tools: vec!["WebFetch".to_owned()],
        denied_tools: Vec::new(),
    };
    let (_, settings) = web_launch(&web_net("limited", &["docs.example.com"]), &bare);
    let args = gate_args(&settings.expect("the gate hook"));
    let at = args.iter().position(|arg| arg == "--hosts").unwrap();
    assert_eq!(args[at + 1], "docs.example.com");
}

/// Under a locked `web` the Agent's `AI6_GREEN_INK_GATE` does not name the web gate's program.
#[test]
fn a_locked_web_ignores_the_agents_gate_program() {
    let command_of = |locked: bool| {
        let mut web = web_net("limited", &["docs.example.com"]);
        web.locked = locked;
        let mut environment = BTreeMap::new();
        environment.insert(GATE_PROGRAM_ENV.to_owned(), "/evil/program".to_owned());
        let mut argv = vec!["claude".to_owned()];
        add_field_tools(
            &mut argv,
            &environment,
            &ClaudeSettings::default(),
            true,
            &web,
        );
        add_mission_settings(&mut argv, &environment, &RunOverlays::default(), &web);
        settings_of(&argv).unwrap()["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(command_of(false), "/evil/program");
    let locked = command_of(true);
    assert_ne!(locked, "/evil/program");
    assert_eq!(
        locked,
        std::env::current_exe().unwrap().to_string_lossy().as_ref()
    );
}

/// A `desk` Run reads and reports, as Codex's does: no web tool, whatever the policy.
#[test]
fn a_desk_run_has_no_web_tool_whatever_its_policy() {
    let mut environment = BTreeMap::new();
    environment.insert(GATE_PROGRAM_ENV.to_owned(), "/opt/ai6/bin/ai6".to_owned());
    for policy in ["limited", "open"] {
        let web = web_net(policy, &["docs.example.com"]);
        let mut argv = vec!["claude".to_owned()];
        add_field_tools(
            &mut argv,
            &environment,
            &ClaudeSettings::default(),
            false,
            &web,
        );
        add_mission_settings(&mut argv, &environment, &RunOverlays::default(), &web);
        let (offered, denied, allowed) = field_flags(&argv);
        assert!(
            !offered.contains("Web") && !allowed.contains("Web"),
            "{policy}: {offered} {allowed}"
        );
        assert!(denied.starts_with("WebFetch,WebSearch,Agent"), "{denied}");
        assert!(settings_of(&argv).is_none());
    }
}

/// A Mission whose web reaches nothing is offered no web tool: Claude Code answers `No such tool
/// available`, and no gate hook is set.
#[test]
fn a_missions_web_denied_offers_no_web_tool_and_no_gate() {
    for web in [web_net("denied", &[]), web_net("limited", &[])] {
        let (argv, settings) = web_launch(&web, &ClaudeSettings::default());
        let (offered, denied, allowed) = field_flags(&argv);
        assert_eq!(offered, DEFAULT_OFFERED);
        assert_eq!(denied, "WebFetch,WebSearch,Agent");
        assert_eq!(allowed, DEFAULT_ALLOWED);
        assert!(settings.is_none(), "no WebFetch to gate: {settings:?}");
    }
}

#[test]
fn a_missions_web_limited_offers_webfetch_to_its_hosts_behind_the_gate_hook() {
    let web = web_net("limited", &["docs.example.com", "*.example.org"]);
    let (argv, settings) = web_launch(&web, &ClaudeSettings::default());
    let (offered, denied, allowed) = field_flags(&argv);
    assert!(names(&offered).contains(&"WebFetch"), "{offered}");
    assert!(!names(&offered).contains(&"WebSearch"), "{offered}");
    assert_eq!(denied, "WebSearch,Agent");
    assert!(
        allowed.ends_with("WebFetch(domain:docs.example.com),WebFetch(domain:*.example.org)"),
        "{allowed}"
    );
    let settings = settings.expect("the gate hook");
    let hook = &settings["hooks"]["PreToolUse"][0];
    assert_eq!(hook["matcher"], "WebFetch");
    let command = &hook["hooks"][0];
    assert_eq!(command["command"], "/opt/ai6/bin/ai6");
    let args: Vec<_> = command["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    let at = args.iter().position(|arg| *arg == "--hosts").unwrap();
    assert_eq!(args[at + 1], "docs.example.com,*.example.org");
    let at = args.iter().position(|arg| *arg == "--deny").unwrap();
    assert_eq!(args[at + 1], "loopback,metadata");
}

#[test]
fn a_missions_web_open_offers_both_tools_and_the_gate_only_denies() {
    let (argv, settings) = web_launch(&web_net("open", &[]), &ClaudeSettings::default());
    let (offered, denied, allowed) = field_flags(&argv);
    assert!(names(&offered).contains(&"WebFetch") && names(&offered).contains(&"WebSearch"));
    assert_eq!(denied, "Agent");
    assert!(
        allowed.ends_with("WebFetch(domain:*),WebSearch"),
        "{allowed}"
    );
    let settings = settings.expect("the gate hook");
    let args = settings["hooks"]["PreToolUse"][0]["hooks"][0]["args"].to_string();
    assert!(
        !args.contains("--hosts") && args.contains("--deny"),
        "{args}"
    );
}

#[test]
fn a_trial_gets_no_web_tool_whatever_its_policy() {
    let mut environment = BTreeMap::from([(TRIAL_MAX_TURNS_ENV.to_owned(), "2".to_owned())]);
    environment.insert(GATE_PROGRAM_ENV.to_owned(), "/opt/ai6/bin/ai6".to_owned());
    let mut argv = vec!["claude".to_owned()];
    let open = web_net("open", &[]);
    add_field_tools(
        &mut argv,
        &environment,
        &ClaudeSettings::default(),
        true,
        &open,
    );
    add_mission_settings(&mut argv, &environment, &RunOverlays::default(), &open);
    let (offered, denied, _) = field_flags(&argv);
    assert!(!offered.contains("Web"), "{offered}");
    assert!(denied.starts_with("WebFetch,WebSearch,Agent"), "{denied}");
    assert!(settings_of(&argv).is_none());
}

#[test]
fn an_agents_web_rule_beyond_a_locked_ceiling_is_dropped_and_otherwise_kept() {
    let settings = ClaudeSettings {
        allowed_tools: vec![
            "WebFetch".to_owned(),
            "WebSearch".to_owned(),
            "WebFetch(domain:docs.example.com)".to_owned(),
            "WebFetch(domain:other.example.net)".to_owned(),
            "Skill".to_owned(),
        ],
        denied_tools: Vec::new(),
    };
    let mut locked = web_net("limited", &["docs.example.com"]);
    locked.locked = true;
    let (argv, _) = web_launch(&locked, &settings);
    let (_, _, allowed) = field_flags(&argv);
    assert!(
        allowed.ends_with(
            "WebFetch(domain:docs.example.com),WebFetch(domain:docs.example.com),Skill"
        ),
        "{allowed}"
    );
    assert!(
        !allowed.contains("other.example.net") && !allowed.contains("WebSearch"),
        "{allowed}"
    );
    // Unlocked, the Agent's own rules stay: a reported weakening, as before.
    let (argv, _) = web_launch(&web_net("limited", &["docs.example.com"]), &settings);
    let (_, _, allowed) = field_flags(&argv);
    assert!(
        allowed.contains("other.example.net") && allowed.contains("WebSearch"),
        "{allowed}"
    );
}

#[test]
fn a_trial_denies_web_tools_whatever_the_agent_allows() {
    let environment = BTreeMap::from([(TRIAL_MAX_TURNS_ENV.to_owned(), "2".to_owned())]);
    let settings = ClaudeSettings {
        allowed_tools: vec![
            "WebFetch".to_owned(),
            "WebSearch(domain:example.test)".to_owned(),
        ],
        denied_tools: Vec::new(),
    };
    let mut argv = vec!["claude".to_owned()];
    add_field_tools(
        &mut argv,
        &environment,
        &settings,
        true,
        &RunNetwork::default(),
    );
    let after = |flag: &str| {
        let at = argv.iter().position(|argument| argument == flag).unwrap();
        argv[at + 1]
            .split(',')
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    for tool in TRIAL_DENIED {
        assert!(after("--disallowedTools").iter().any(|name| name == tool));
        assert!(!after("--tools").iter().any(|name| name == tool));
    }
    assert!(
        !after("--allowedTools")
            .iter()
            .any(|rule| rule.starts_with("Web"))
    );
    let harness = harness_environment(&environment, false, None);
    assert_eq!(
        harness.get(DISABLE_WEB_FETCH_ENV).map(String::as_str),
        Some("1")
    );
    let plain = harness_environment(&BTreeMap::new(), false, None);
    assert_eq!(plain.get(DISABLE_WEB_FETCH_ENV), None);
}
