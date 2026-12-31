use super::facts::*;
use super::*;
use crate::directorates::m::assistant::{AssistantSettings, NetworkPolicy, SharedRepo};
use crate::directorates::m::roster::Roster;
use crate::directorates::q::LoadoutCatalog;

fn judges() -> (EffectivePolicy, EffectivePolicy) {
    let layers = PolicyLayers::fresh().unwrap();
    let default = layers.effective().unwrap();
    let open = layers
        .with_record(PoliciesRecord {
            using: "open".to_owned(),
            ..PoliciesRecord::default()
        })
        .unwrap()
        .effective()
        .unwrap();
    (default, open)
}

/// The keys `default` finds in `facts`, and that `open` finds nothing.
fn keys(facts: &StationFacts) -> Vec<String> {
    let (default, open) = judges();
    assert!(open.judge_facts(facts).unwrap().is_empty());
    let findings = default.judge_facts(facts).unwrap();
    let mut keys: Vec<String> = findings
        .found
        .iter()
        .map(|finding| {
            assert_eq!(finding.section, "facts");
            assert_eq!(finding.response, OnUnmet::Report);
            assert!(finding.note.is_some(), "{} has its note", finding.key);
            finding.key.clone()
        })
        .collect();
    keys.sort();
    keys
}

fn roster(operations: &str) -> Roster {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("operations.toml"), operations).unwrap();
    Roster::read_dir(directory.path()).unwrap()
}

#[test]
pub(super) fn a_station_with_nothing_standing_out_has_no_facts_to_report() {
    let facts = StationFacts::of(&roster("[operation.A]\n"), None, None, None, false);
    assert_eq!(facts, StationFacts::default());
    assert_eq!(keys(&facts), Vec::<String>::new());
}

#[test]
pub(super) fn each_secret_fact_is_a_list_of_names() {
    let catalog = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        "[loadout.007]\nsecrets = ['absolute', 'env', 'open', 'ink', 'fine']\n\
         [secret_provider.elsewhere]\nprovider = 'file'\ndir = '/somewhere/else'\n\
         [secret_provider.here]\nprovider = 'remote'\nask_this_machine = true\n\
         [secret_provider.there]\nprovider = 'remote'\naddress = 'vaults.example:7'\n\
         [secret_provider.door]\nprovider = 'remote'\naddress = 'unix:/run/vaults.sock'\n\
         [secret_provider.loop]\nprovider = 'remote'\naddress = 'tcp://127.0.0.1:7'\npeer = 'sha256:00'\n\
         [secret_provider.known]\nprovider = 'remote'\naddress = 'vaults.example:7'\nidentity = '/keys/id'\n\
         [secret_provider.own]\nprovider = 'remote'\naddress = 'vaults.example:7'\n\
         identity = '/var/secrets/vaults/id'\n\
         [secret_provider.vault]\nprovider = 'vault-file'\npath = '../vault'\n\
         [secret.absolute]\nprovider = 'file'\nkey = '/etc/token'\noperations = ['G']\n\
         [secret.env]\nprovider = 'env'\nkey = 'TOKEN'\noperations = ['G']\n\
         [secret.open]\nprovider = 'file'\nkey = 'open'\n\
         [secret.ink]\nprovider = 'file'\nkey = 'ink'\noperations = ['G']\ngreen_ink = true\n\
         [secret.fine]\nprovider = 'vault'\nkey = 'fine'\noperations = ['G']\n",
    )
    .unwrap();
    let facts = SecretFacts::of(&catalog, Some(std::path::Path::new("/var/secrets")));
    assert_eq!(
        facts.providers_outside_secrets_dir,
        ["elsewhere", "known", "vault"]
    );
    assert_eq!(
        facts.providers_asking_this_machine,
        ["door", "here", "loop"]
    );
    assert_eq!(facts.outside_secrets_dir, ["absolute"]);
    assert_eq!(facts.from_environment_or_inline, ["env"]);
    assert_eq!(facts.served_to_every_operation, ["open"]);
    assert_eq!(facts.green_ink_unlocked_by_any_target, ["ink"]);
    assert_eq!(facts.green_ink_from_station_files, ["ink"]);

    let all = StationFacts {
        secrets: facts,
        ..StationFacts::default()
    };
    assert_eq!(
        keys(&all),
        [
            "secrets.from_environment_or_inline",
            "secrets.green_ink_from_station_files",
            "secrets.green_ink_unlocked_by_any_target",
            "secrets.outside_secrets_dir",
            "secrets.providers_asking_this_machine",
            "secrets.providers_outside_secrets_dir",
            "secrets.served_to_every_operation",
        ]
    );
    // A secret kept in the secrets directory, listing its Operations, is none of them.
    let clean = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        "[loadout.007]\nsecrets = ['fine']\n\
         [secret.fine]\nprovider = 'file'\nkey = 'fine'\noperations = ['G']\n",
    )
    .unwrap();
    assert_eq!(
        SecretFacts::of(&clean, Some(std::path::Path::new("/var/secrets"))),
        SecretFacts::default()
    );
}

#[test]
pub(super) fn each_assistant_fact_is_one_the_old_list_told() {
    let settings = AssistantSettings::builder()
        .allow_elevated(true)
        .network(NetworkPolicy::Open, Vec::new())
        .interpreters(vec!["python3".to_owned(), "bash".to_owned()])
        .shared("team", SharedRepo::new("/srv/team.git").writable(true))
        .build();
    let facts = AssistantFacts::of(&settings, true);
    assert_eq!(facts.network_reach, NetworkReach::Any);
    assert_eq!(facts.shell_interpreters, ["bash"]);
    assert!(facts.runs_elevated_by_allowance);
    assert_eq!(facts.repositories_written_without_asking, ["team"]);
    let station = StationFacts {
        assistant: facts,
        ..StationFacts::default()
    };
    assert_eq!(
        keys(&station),
        [
            "assistant.network_reach",
            "assistant.repositories_written_without_asking",
            "assistant.runs_elevated_by_allowance",
            "assistant.shell_interpreters",
        ]
    );
    // On a Station that is not elevated the allowance reaches nothing; `limited` with no host
    // reaches nothing either.
    let quiet = AssistantSettings::builder()
        .allow_elevated(true)
        .network(NetworkPolicy::Limited, Vec::new())
        .build();
    assert_eq!(AssistantFacts::of(&quiet, false), AssistantFacts::default());
    let hosts = AssistantSettings::builder()
        .network(NetworkPolicy::Limited, vec!["example.test".to_owned()])
        .build();
    assert_eq!(
        AssistantFacts::of(&hosts, false).network_reach,
        NetworkReach::Hosts
    );
}

#[test]
pub(super) fn each_operation_fact_names_the_operations() {
    let roster = roster(
        "[operation.A]\n\
         [operation.B]\nweb = \"open\"\nweb_denied = [\"loopback\"]\n\
         [operation.C]\nweb = \"limited\"\nweb_hosts = [\"example.test\"]\n\
         [operation.D]\nworkspace = { settings = { allow_rewritten_base = true } }\n",
    );
    let facts = OperationFacts::of(&roster);
    assert_eq!(facts.web_open, ["B"]);
    assert_eq!(facts.web_limited, ["C"]);
    assert_eq!(facts.web_denied_missing, ["B"]);
    assert_eq!(facts.rewritten_base_allowed, ["D"]);
    let station = StationFacts {
        operations: facts,
        ..StationFacts::default()
    };
    assert_eq!(
        keys(&station),
        [
            "operations.rewritten_base_allowed",
            "operations.web_denied_missing",
            "operations.web_limited",
            "operations.web_open",
        ]
    );
}

#[test]
pub(super) fn each_plugin_fact_names_the_libraries() {
    use crate::directorates::registry::bona_fides::{LibraryPin, PinSet};
    let sha1 = format!("sha1:{}", "ab".repeat(20))
        .parse::<coqui_peer::PeerId>()
        .unwrap();
    let sha256 = format!("sha256:{}", "cd".repeat(32))
        .parse::<coqui_peer::PeerId>()
        .unwrap();
    let old = LibraryPin::digest("old.so", sha1);
    let fine = LibraryPin::digest("fine.so", sha256);
    let mut reaching = LibraryPin::digest("reach.so", sha256);
    reaching.reach = vec!["guacara_secrets".to_owned()];
    let mut pins = PinSet::new();
    pins.libraries = vec![old, fine, reaching];
    let facts = PluginFacts::of(Some(&pins));
    assert_eq!(facts.sha1_pinned, ["old.so"]);
    assert_eq!(facts.reaches_other_providers, ["reach.so"]);
    assert!(facts.publisher_signature_alone.is_empty());
    assert_eq!(PluginFacts::of(None), PluginFacts::default());
    let station = StationFacts {
        plugins: facts,
        ..StationFacts::default()
    };
    assert_eq!(
        keys(&station),
        ["plugins.reaches_other_providers", "plugins.sha1_pinned"]
    );
}

#[test]
pub(super) fn remaining_operation_agent_pool_unex_sealing_and_gateway_facts() {
    use crate::directorates::m::config::{StoredRecord, UnexRecord};
    use crate::directorates::q::sealing::{DEFAULT_DEVICE_LIFETIME_MAX, Trust};
    use crate::directorates::q::{Account, AccountKind, AccountPool, ProvidedAccount};

    // Operation parent web_denied drop & source setup facts + Agent green ink gate env.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("operations.toml"),
        "[operation.P]\nweb = \"open\"\nweb_denied = [\"loopback\", \"link-local\", \"metadata\", \"private\", \"internal.example\"]\n\
         [operation.C]\nparent = \"P\"\nweb = \"open\"\nweb_denied = [\"loopback\", \"link-local\", \"metadata\", \"private\"]\n\
         workspace = { settings = { allow_rewritten_base = true } }\n\
         [operation.C.sources.gh]\nreopen = \"comment\"\nca_file = \"ca.pem\"\n\
         decisions = { approvers = [\"alice\"] }\npreflight = { settle_unverified = true }\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("agents.toml"),
        "[agent.007]\nhandler = \"claude\"\n[agent.007.env]\nAI6_GREEN_INK_GATE = \"/bin/custom-gate\"\n",
    )
    .unwrap();
    let roster = Roster::read_dir(dir.path()).unwrap();
    let facts = StationFacts::of(&roster, None, None, None, false);
    assert_eq!(facts.operations.web_denied_dropped_from_parent, ["C"]);
    assert_eq!(facts.operations.sources_ca_file, ["C.gh"]);
    assert_eq!(facts.operations.sources_reopen_comment, ["C.gh"]);
    assert_eq!(facts.operations.sources_decisions, ["C.gh"]);
    assert_eq!(facts.operations.sources_settle_unverified, ["C.gh"]);
    assert_eq!(facts.agents.green_ink_gate, ["007"]);

    // Pools facts: login on disk, plain http beyond loopback, inline credentials.
    let mut http_settings = crate::provider_settings::ChosenSettings::new();
    http_settings.insert("base_url", "http://10.0.0.5:8080");
    let pool = AccountPool::new("team", "claude")
        .account(Account::new("disk", AccountKind::ConfigDir).dir("/tmp/cfg"))
        .account(Account::from_provider(
            "http",
            ProvidedAccount::new("coqui-acp-anthropic", "api-key").settings(http_settings),
        ));
    let pfacts = PoolFacts::of_pools([&pool]);
    assert_eq!(pfacts.login_on_disk, ["team/disk"]);
    assert_eq!(pfacts.plain_http_beyond_loopback, ["team.http"]);

    // Unex inline credentials.
    let unex = StoredRecord::from_serde(&serde_json::json!({
        "authenticators": [
            { "provider": "coqui_access_negotiate" },
            { "provider": "coqui_access_negotiate",
              "config": { "channel_binding": "when-sent", "ntlm": true } },
            { "provider": "coqui_access_negotiate",
              "config": { "channel_binding": "required", "ntlm": false } },
            { "provider": "other", "config": { "channel_binding": "off", "ntlm": true } }
        ],
        "directory_config": { "api_token": "raw-secret" }
    }))
    .unwrap()
    .read::<UnexRecord>()
    .unwrap();
    let ufacts = UnexFacts::of(&unex);
    assert_eq!(ufacts.inline_credentials, ["directory_config.api_token"]);
    assert_eq!(ufacts.negotiate_binding, ["authenticators[1]: when-sent"]);
    assert_eq!(ufacts.negotiate_ntlm, ["authenticators[1]"]);

    // Sealing facts.
    let trust = Trust::unsigned()
        .into_builder()
        .device_lifetime_max(DEFAULT_DEVICE_LIFETIME_MAX + 60.0)
        .build();
    let sfacts = SealingFacts::of_trust_and_status(&trust, true, true);
    let station = StationFacts {
        sealing: sfacts,
        gateway: GatewayFacts {
            shared_station_token_accepted: true,
            agent_link_sees_proxy_address: true,
            public_pages_on_api_origin: true,
        },
        pools: PoolFacts {
            inline_credentials: vec!["team.http".to_owned()],
            ..pfacts
        },
        unex: ufacts,
        records: RecordFacts {
            inline_credentials: vec!["agent.coder.handler_settings.api_key".to_owned()],
        },
        ..facts
    };
    let k = keys(&station);
    for expected in [
        "agents.green_ink_gate",
        "gateway.agent_link_sees_proxy_address",
        "gateway.public_pages_on_api_origin",
        "gateway.shared_station_token_accepted",
        "operations.sources_ca_file",
        "operations.sources_decisions",
        "operations.sources_reopen_comment",
        "operations.sources_settle_unverified",
        "operations.web_denied_dropped_from_parent",
        "pools.inline_credentials",
        "pools.login_on_disk",
        "pools.plain_http_beyond_loopback",
        "records.inline_credentials",
        "sealing.device_lifetime_max",
        "sealing.uncertified_stations",
        "sealing.unsigned",
        "unex.inline_credentials",
        "unex.negotiate_binding",
        "unex.negotiate_ntlm",
    ] {
        assert!(
            k.contains(&expected.to_owned()),
            "missing {expected} in {k:?}"
        );
    }
}

#[test]
pub(super) fn moment_facts_refuse_by_default_and_name_policy_layer_and_rule() {
    let (default, open) = judges();

    // beside_local_missions: `default` reports it with its reason and places her, `attended`
    // refuses, `open` says nothing.
    let finding = default.judge_beside_local_missions(true).unwrap();
    assert_eq!(finding.response, OnUnmet::Report);
    let reported = finding.line();
    assert!(
        reported.contains("\"default\"") && reported.contains("assistant.beside_local_missions"),
        "{reported}"
    );
    assert!(default.judge_beside_local_missions(false).is_none());
    assert!(open.judge_beside_local_missions(true).is_none());
    let attended = PolicyLayers::fresh()
        .unwrap()
        .with_record(PoliciesRecord {
            using: "attended".to_owned(),
            ..PoliciesRecord::default()
        })
        .unwrap()
        .effective()
        .unwrap();
    assert_eq!(attended.name(), "attended");
    let finding = attended.judge_beside_local_missions(true).unwrap();
    assert_eq!(finding.response, OnUnmet::Refuse);
    let refused = finding.refusal_line();
    assert!(
        refused.contains("\"attended\"")
            && refused.contains("in the install layer")
            && refused.contains("assistant.beside_local_missions"),
        "{refused}"
    );
    assert!(attended.judge_beside_local_missions(false).is_none());

    // charge.keeper_clearance
    let charge_err = default
        .judge_charge_keeper("operation:G", "chief", "field")
        .unwrap_err();
    assert!(
        charge_err.contains("\"default\"")
            && charge_err.contains("in the install layer")
            && charge_err.contains("charge.keeper_clearance"),
        "{charge_err}"
    );
    assert!(
        default
            .judge_charge_keeper("operation:G", "chief", "00")
            .unwrap()
            .is_none()
    );

    // address.has_login
    let addr_err = default
        .judge_address_login("https://user:pass@example.test/api")
        .unwrap_err();
    assert!(
        addr_err.contains("\"default\"")
            && addr_err.contains("in the install layer")
            && addr_err.contains("address.has_login"),
        "{addr_err}"
    );
    assert!(
        default
            .judge_address_login("https://example.test/api")
            .unwrap()
            .is_none()
    );

    // peer.pin_digest and peer.certificate_in_dates
    let md5_err = default.judge_peer("md5", true).unwrap_err();
    assert!(
        md5_err.contains("peer.pin_digest") && md5_err.contains("in the install layer"),
        "{md5_err}"
    );
    assert!(default.judge_peer("sha1", true).unwrap().is_empty());
    assert!(default.judge_peer("sha256", true).unwrap().is_empty());
    let cert_err = default.judge_peer("sha256", false).unwrap_err();
    assert!(
        cert_err.contains("peer.certificate_in_dates") && cert_err.contains("in the install layer"),
        "{cert_err}"
    );
}

#[test]
pub(super) fn an_unknown_clearance_is_refused_by_the_default_profile() {
    let (default, open) = judges();
    let refused = default
        .judge_unknown_clearance("claude at field")
        .unwrap_err();
    assert!(
        refused.contains("handler.clearance_unknown is [claude at field]"),
        "{refused}"
    );
    assert!(
        open.judge_unknown_clearance("claude at field")
            .unwrap()
            .is_none()
    );
}

#[test]
pub(super) fn a_runner_of_another_build_and_an_ambient_login_are_reported_and_a_profile_may_refuse()
{
    let (default, open) = judges();
    let what =
        "the runner on Theater \"field\" is 1.0.0 a1 (wire 1); this Station is 1.0.0 b2 (wire 1)";
    let login = "Agent \"007\", route codex/m: ~/.codex/auth.json";

    // The shipped default reports both, and goes on.
    let runner = default.judge_runner_build(what).unwrap().unwrap();
    assert_eq!(
        (runner.key.as_str(), runner.response),
        ("runner.other_build", OnUnmet::Report)
    );
    assert!(
        runner.value.contains("a1") && runner.value.contains("b2"),
        "{runner:?}"
    );
    let ambient = default.judge_route_ambient_login(login).unwrap().unwrap();
    assert_eq!(
        (ambient.key.as_str(), ambient.response),
        ("route.ambient_login", OnUnmet::Report)
    );
    assert!(ambient.value.contains(".codex/auth.json"), "{ambient:?}");

    // `open` holds no rule on either.
    assert!(open.judge_runner_build(what).unwrap().is_none());
    assert!(open.judge_route_ambient_login(login).unwrap().is_none());

    // A profile derived from `default` that refuses them names the layer and the rule.
    for key in ["runner.other_build", "route.ambient_login"] {
        let judged = |policy: &EffectivePolicy| {
            if key == "runner.other_build" {
                policy.judge_runner_build(what)
            } else {
                policy.judge_route_ambient_login(login)
            }
        };
        let mut strict = PolicyRecord {
            base: Some("default".to_owned()),
            ..PolicyRecord::default()
        };
        strict.rules.insert(
            "facts".to_owned(),
            BTreeMap::from([(
                key.to_owned(),
                PolicyRule {
                    values: Some(Vec::new()),
                    on_unmet: Some(OnUnmet::Refuse),
                    ..PolicyRule::new(RuleKind::ItemsEqual)
                },
            )]),
        );
        let record = PoliciesRecord {
            using: "strict".to_owned(),
            policy: BTreeMap::from([("strict".to_owned(), strict)]),
        };
        let profile = PolicyLayers::new(Install::shipped().unwrap().clone(), None, record)
            .unwrap()
            .effective()
            .unwrap();
        let refused = judged(&profile).unwrap_err();
        assert!(
            refused.contains(key)
                && refused.contains("\"strict\"")
                && refused.contains("in the record layer"),
            "{refused}"
        );
    }
}

/// `grant.reaches`: a grant that lets its subject run programs or reach other hosts is a fact the
/// profile in force judges, reported by `default`, taken by `open`, and refused where a profile
/// says so.
#[test]
pub(super) fn a_grant_that_reaches_beyond_reading_is_judged_by_the_profile_in_force() {
    let (default, open) = judges();
    let allow = |names: &[&str]| {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    };

    assert_eq!(
        GrantFacts::of(&allow(&["power", "info", "exec", "forward.listen"])).reaches,
        ["exec", "forward.listen", "power"],
        "in the order the fact lists them"
    );
    assert!(
        default
            .judge_node_grant(&allow(&["info", "fs.read"]))
            .unwrap()
            .is_empty()
    );
    let reported = default
        .judge_node_grant(&allow(&["info", "exec", "shell"]))
        .unwrap();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert_eq!(reported[0].key, "grant.reaches");
    assert!(
        reported[0].value.contains("exec") && reported[0].value.contains("shell"),
        "{reported:?}"
    );
    assert_eq!(reported[0].response, OnUnmet::Report);
    assert!(
        open.judge_node_grant(&allow(&["exec", "power"]))
            .unwrap()
            .is_empty()
    );

    let mut record = PoliciesRecord {
        using: "no-power".to_owned(),
        ..PoliciesRecord::default()
    };
    let mut custom = PolicyRecord {
        base: Some("default".to_owned()),
        ..PolicyRecord::default()
    };
    custom.rules.insert(
        "facts".to_owned(),
        BTreeMap::from([(
            "grant.reaches".to_owned(),
            PolicyRule {
                values: Some(vec![
                    "exec".to_owned(),
                    "shell".to_owned(),
                    "session".to_owned(),
                ]),
                on_unmet: Some(OnUnmet::Refuse),
                ..PolicyRule::new(RuleKind::SubsetOf)
            },
        )]),
    );
    record.policy.insert("no-power".to_owned(), custom);
    let chosen = PolicyLayers::new(Install::shipped().unwrap().clone(), None, record)
        .unwrap()
        .effective()
        .unwrap();
    assert!(
        chosen
            .judge_node_grant(&allow(&["exec", "shell"]))
            .unwrap()
            .is_empty()
    );
    let refused = chosen
        .judge_node_grant(&allow(&["exec", "power"]))
        .unwrap_err();
    assert!(
        refused.contains("no-power") && refused.contains("grant.reaches"),
        "{refused}"
    );
}

/// `repair.unattended` and `repair.permitted`: the profile in force says, per verb, whether a
/// repair of a Station's host runs, waits for a person, or is refused.
#[test]
pub(super) fn a_repair_of_a_stations_host_runs_waits_or_is_refused_as_the_profile_says() {
    let (default, open) = judges();
    for verb in [
        "status",
        "logs",
        "config-check",
        "restart",
        "exec",
        "read",
        "write",
        "list",
        "terminal",
        "install",
        "rollback",
    ] {
        assert_eq!(
            default.judge_station_repair(verb).unwrap(),
            RepairWay::Take,
            "{verb}"
        );
    }
    for verb in ["power", "account"] {
        match default.judge_station_repair(verb).unwrap() {
            RepairWay::Decide(finding) => {
                assert_eq!(finding.key, "repair.unattended", "{verb}");
                assert_eq!(finding.response, OnUnmet::Report);
                assert!(finding.value.contains(verb), "{finding:?}");
            }
            other => panic!("{verb}: {other:?}"),
        }
    }
    match default.judge_station_repair("format-disk").unwrap() {
        RepairWay::Refuse(line) => assert!(line.contains("repair.permitted"), "{line}"),
        other => panic!("an unknown verb: {other:?}"),
    }
    assert_eq!(
        open.judge_station_repair("install").unwrap(),
        RepairWay::Take
    );

    // A profile a person chose: restart waits for a decision and power is refused.
    let mut record = PoliciesRecord {
        using: "careful".to_owned(),
        ..PoliciesRecord::default()
    };
    let mut custom = PolicyRecord {
        base: Some("default".to_owned()),
        ..PolicyRecord::default()
    };
    let named = |names: &[&str], on_unmet| PolicyRule {
        values: Some(names.iter().map(|name| (*name).to_owned()).collect()),
        on_unmet,
        ..PolicyRule::new(RuleKind::SubsetOf)
    };
    custom.rules.insert(
        "facts".to_owned(),
        BTreeMap::from([
            (
                "repair.unattended".to_owned(),
                named(&["status", "logs"], None),
            ),
            (
                "repair.permitted".to_owned(),
                named(
                    &["status", "logs", "restart", "install"],
                    Some(OnUnmet::Refuse),
                ),
            ),
        ]),
    );
    record.policy.insert("careful".to_owned(), custom);
    let chosen = PolicyLayers::new(Install::shipped().unwrap().clone(), None, record)
        .unwrap()
        .effective()
        .unwrap();
    assert_eq!(
        chosen.judge_station_repair("logs").unwrap(),
        RepairWay::Take
    );
    assert!(matches!(
        chosen.judge_station_repair("restart").unwrap(),
        RepairWay::Decide(_)
    ));
    match chosen.judge_station_repair("power").unwrap() {
        RepairWay::Refuse(line) => assert!(
            line.contains("careful") && line.contains("repair.permitted"),
            "{line}"
        ),
        other => panic!("{other:?}"),
    }
}
#[test]
pub(super) fn an_assistant_session_on_an_acp_agent_without_a_tool_limit_is_outside_the_default_profile()
 {
    let (default, open) = judges();
    let entry = "Agent \"moneypenny\": its handler_settings set neither tools_limited nor \
                 tool_profile_flag";
    let found = default.judge_assistant_tool_limit(entry).unwrap().unwrap();
    assert_eq!(
        (found.key.as_str(), found.response),
        ("assistant.without_tool_limit", OnUnmet::Report)
    );
    // It names the Agent and the setting that is missing.
    assert!(
        found.value.contains("moneypenny") && found.value.contains("tool_profile_flag"),
        "{found:?}"
    );
    assert!(found.note.is_some(), "{found:?}");
    // A profile the person chose that holds no rule on it reports nothing.
    assert!(open.judge_assistant_tool_limit(entry).unwrap().is_none());
    // And no fact, no finding: a Station whose Agents declare a limit has nothing to list.
    assert_eq!(
        keys(&StationFacts::default()),
        Vec::<String>::new(),
        "defaults give none"
    );
}

/// `host.unattended` and `host.permitted`: the profile in force says, per verb, whether an act of a
/// Station's charge on its host or a Theater runs, waits for a person, or is refused.
#[test]
pub(super) fn a_station_charge_act_on_its_host_runs_waits_or_is_refused_as_the_profile_says() {
    let (default, open) = judges();
    for verb in HostFacts::VERBS {
        assert_eq!(
            default.judge_station_host(verb).unwrap(),
            RepairWay::Take,
            "{verb}"
        );
        assert_eq!(open.judge_station_host(verb).unwrap(), RepairWay::Take);
    }
    match default.judge_station_host("format-disk").unwrap() {
        RepairWay::Refuse(line) => assert!(line.contains("host.permitted"), "{line}"),
        other => panic!("an unknown verb: {other:?}"),
    }
}

/// A profile a person chose holds some acts for a person and refuses others, apart from what it
/// says of repairs.
#[cfg(feature = "daemon")]
#[test]
pub(super) fn a_profile_a_person_chose_holds_and_refuses_station_charge_acts_by_its_own_rules() {
    // Only reading and listing run on their own, and no terminal.
    let chosen = crate::station::node::host::tests::chosen_for(
        "host",
        &["read", "list"],
        &["exec", "read", "write", "list"],
    );
    assert_eq!(chosen.judge_station_host("read").unwrap(), RepairWay::Take);
    match chosen.judge_station_host("exec").unwrap() {
        RepairWay::Decide(finding) => assert_eq!(finding.key, "host.unattended"),
        other => panic!("{other:?}"),
    }
    match chosen.judge_station_host("terminal").unwrap() {
        RepairWay::Refuse(line) => assert!(
            line.contains("careful") && line.contains("host.permitted"),
            "{line}"
        ),
        other => panic!("{other:?}"),
    }
    // A repair's profile is its own: holding a repair verb holds no host act.
    let repairs = crate::station::node::host::tests::chosen(&["status"], &["status"]);
    assert_eq!(repairs.judge_station_host("exec").unwrap(), RepairWay::Take);
}

#[test]
pub(super) fn what_the_station_verifies_by_itself_is_what_the_profile_lets_it() {
    let (default, open) = judges();
    let attended = PolicyLayers::fresh()
        .unwrap()
        .with_record(PoliciesRecord {
            using: "attended".to_owned(),
            ..PoliciesRecord::default()
        })
        .unwrap()
        .effective()
        .unwrap();
    for what in [
        "probe-on-entry",
        "derived-deliverables",
        "claims",
        "unowned",
    ] {
        assert!(default.accepts_verification(what), "default {what}");
        assert!(open.accepts_verification(what), "open {what}");
        assert!(!attended.accepts_verification(what), "attended {what}");
    }
    // A kind the rule does not list is outside it, as a fact the Station reports.
    assert!(!default.accepts_verification("something-else"));
}

/// A credential written as a value in the settings of a provider a record chose is a fact that names the record and
/// the setting, in each family, and a reference or a setting that only names where one is kept is none.
#[test]
fn a_credential_written_as_a_value_in_a_records_provider_settings_is_a_fact_naming_the_record() {
    use crate::ChosenSettings;
    use crate::directorates::m::roster::{Agent, AgentRole, Operation};
    use crate::directorates::m::source_instance::SourceInstance;
    use crate::directorates::m::theaters::{Theater, TheaterAccess, Theaters, TransportAccess};

    let mut operation = Operation::new("site");
    operation.roster = vec!["coder".to_owned()];
    let mut source = SourceInstance::targeting(Some("tracker"), "board");
    source.settings = source
        .settings
        .with("api_token", "held-text")
        .with("token_env", "NAME_OF_A_VARIABLE")
        .with("project_key", "ABC");
    operation.sources.insert("tracker".to_owned(), source);
    let mut coder = Agent::new("coder");
    coder.handler = Some("mock-agent".to_owned());
    coder.roles = vec!["case-officer".to_owned()];
    coder.handler_settings = ChosenSettings::new().with("password", "held-text");
    let roster = Roster::builder()
        .operation(operation)
        .agent(coder)
        .role(AgentRole::new(
            "case-officer",
            "Runs a Mission.",
            "Report to M.",
        ))
        .build()
        .unwrap();
    let mut transport = TransportAccess::new("remote-shell");
    transport.config = ChosenSettings::new().with("passphrase", "held-text");
    let mut theaters = Theaters::default();
    theaters
        .insert(Theater::new("box", TheaterAccess::Transport(transport)))
        .unwrap();

    let facts = RecordFacts::of(&roster, &theaters, None);
    assert_eq!(
        facts.inline_credentials,
        [
            "agent.coder.handler_settings.password",
            "operation.site.sources.tracker.api_token",
            "theater.box.passphrase",
        ]
    );
    assert!(
        !format!("{facts:?}").contains("held-text"),
        "a fact names the setting and never its text"
    );

    let station = StationFacts::default().with_record_credentials(&roster, &theaters, None);
    let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
        .judge_facts(&station)
        .unwrap();
    let finding = findings
        .iter()
        .find(|finding| finding.key == "records.inline_credentials")
        .expect("a credential written as a value is a finding");
    assert!(!format!("{finding:?}").contains("held-text"));

    // What a provider's schema marks is said beside it, and what both ways find is said once.
    let both = StationFacts::default()
        .with_record_credentials(&roster, &theaters, None)
        .with_written_credentials(vec![
            "theater.box.passphrase".to_owned(),
            "secret_provider.door.way_in".to_owned(),
        ]);
    assert_eq!(
        both.records.inline_credentials,
        [
            "agent.coder.handler_settings.password",
            "operation.site.sources.tracker.api_token",
            "secret_provider.door.way_in",
            "theater.box.passphrase",
        ]
    );

    // One the `inline` provider holds is said wherever it stands: a record takes it in any setting.
    let inline = guatiao::Map::from_iter([
        ("provider", guatiao::Value::from("inline")),
        ("value", guatiao::Value::from("held-text")),
    ]);
    let mut maker = crate::directorates::m::theaters::EphemeralAccess::new("maker");
    maker.config = ChosenSettings::new().with("mode", inline.clone());
    theaters
        .insert(Theater::new("made", TheaterAccess::Ephemeral(maker)))
        .unwrap();
    let mut transport = TransportAccess::new("remote-shell");
    transport.config = ChosenSettings::new().with("mode", inline);
    theaters
        .insert(Theater::new("other", TheaterAccess::Transport(transport)))
        .unwrap();
    let facts = RecordFacts::of(&Roster::builder().build().unwrap(), &theaters, None);
    assert_eq!(
        facts.inline_credentials,
        [
            "theater.box.passphrase",
            "theater.made.mode",
            "theater.other.mode"
        ]
    );
    assert!(!format!("{facts:?}").contains("held-text"));

    let clean = StationFacts::default().with_record_credentials(
        &Roster::builder().build().unwrap(),
        &Theaters::default(),
        None,
    );
    assert!(clean.records.inline_credentials.is_empty());
}
