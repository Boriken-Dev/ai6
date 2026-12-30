use std::time::Duration;

use guatiao::ToValue;

use super::*;
use crate::bounds::{Limit, Seconds, TimeLimit};
use crate::directorates::m::config::StationRuntime;
use crate::station::limits::FetchOrigins;

fn layers(record: PoliciesRecord) -> PolicyLayers {
    PolicyLayers::new(Install::shipped().unwrap().clone(), None, record).unwrap()
}

fn using(name: &str) -> PoliciesRecord {
    PoliciesRecord {
        using: name.to_owned(),
        ..PoliciesRecord::default()
    }
}

fn judge(policy: &EffectivePolicy, station: &StationRuntime) -> Findings {
    policy
        .judge_record(
            ConfigRecord::Station,
            ConfigRecord::SINGLETON_KEY,
            None,
            &station.to_value().unwrap(),
        )
        .unwrap()
}

fn rule(kind: RuleKind, value: &str) -> PolicyRule {
    PolicyRule {
        value: Some(value.to_owned()),
        ..PolicyRule::new(kind)
    }
}

fn with_rules(section: &str, key: &str, rule: PolicyRule) -> PolicyRecord {
    PolicyRecord {
        rules: BTreeMap::from([(section.to_owned(), BTreeMap::from([(key.to_owned(), rule)]))]),
        ..PolicyRecord::default()
    }
}

fn limits(section: &str, key: &str, rule: PolicyRule) -> LimitsFile {
    LimitsFile {
        limits: BTreeMap::from([(section.to_owned(), BTreeMap::from([(key.to_owned(), rule)]))]),
    }
}

fn refusing(kind: RuleKind, value: &str) -> PolicyRule {
    PolicyRule {
        on_unmet: Some(OnUnmet::Refuse),
        ..rule(kind, value)
    }
}

/// Each case changes a Station's settings and names the keys the producers of the old lists
/// Golden `(table.key)` list each case of [`StationRuntime`] produces under `default`.
type Case = (
    &'static str,
    &'static [&'static str],
    fn(&mut StationRuntime),
);

#[allow(clippy::too_many_lines)]
fn cases() -> Vec<Case> {
    vec![
        ("nothing changed", &[], |_| {}),
        ("a limit at its default", &[], |s| {
            s.accounts.host_secret_lookups = Limit::at(8);
            s.peers.pin_attempts = 1;
            s.peers.retire_after = Seconds::new(7 * 24 * 3600);
        }),
        ("a limit smaller than its default", &[], |s| {
            s.accounts.host_fetches = Limit::at(0);
            s.accounts.host_fetch_timeout = TimeLimit::secs(1);
            s.secret_prompts.presence = Seconds::new(1);
            s.sources.poll_deadline = TimeLimit::secs(5);
            s.sources.retry_after_max = Seconds::new(1);
        }),
        (
            "a deadline longer than its default, which was never listed",
            &[],
            |s| {
                s.sources.poll_deadline = TimeLimit::secs(3600);
            },
        ),
        (
            "validate_targets off",
            &["approvals.validate_targets"],
            |s| s.approvals.validate_targets = false,
        ),
        (
            "enact_on_expiry_for_green_ink on",
            &["approvals.enact_on_expiry_for_green_ink"],
            |s| s.approvals.enact_on_expiry_for_green_ink = true,
        ),
        ("re_asks 4", &["approvals.re_asks"], |s| {
            s.approvals.re_asks = Limit::at(4)
        }),
        ("re_asks 3 as shipped", &[], |s| {
            s.approvals.re_asks = Limit::at(3)
        }),
        ("re_asks unbounded", &["approvals.re_asks"], |s| {
            s.approvals.re_asks = Limit::UNBOUNDED
        }),
        ("audit_reads off", &["api.audit_reads"], |s| {
            s.api.audit_reads = false
        }),
        (
            "redact_issued_secrets off",
            &["ledger.redact_issued_secrets"],
            |s| s.ledger.redact_issued_secrets = false,
        ),
        ("redact_retained off", &["secrets.redact_retained"], |s| {
            s.secrets.redact_retained = false
        }),
        (
            "every overlay bound lifted and unpinned overlays issued",
            &[
                "overlays.bytes",
                "overlays.context_bytes",
                "overlays.file_bytes",
                "overlays.files",
                "overlays.manifest_bytes",
                "overlays.manifest_depth",
                "overlays.output_bytes",
                "overlays.unpinned",
            ],
            |s| {
                s.overlays.manifest_bytes = Limit::UNBOUNDED;
                s.overlays.manifest_depth = Limit::UNBOUNDED;
                s.overlays.files = Limit::UNBOUNDED;
                s.overlays.bytes = Limit::UNBOUNDED;
                s.overlays.file_bytes = Limit::UNBOUNDED;
                s.overlays.context_bytes = Limit::UNBOUNDED;
                s.overlays.output_bytes = Limit::UNBOUNDED;
                s.overlays.unpinned = true;
            },
        ),
        (
            "host_fetch_origins any",
            &["accounts.host_fetch_origins"],
            |s| s.accounts.host_fetch_origins = FetchOrigins::Any,
        ),
        (
            "host_secret_lookups larger",
            &["accounts.host_secret_lookups"],
            |s| s.accounts.host_secret_lookups = Limit::at(9),
        ),
        (
            "host_secret_lookups lifted",
            &["accounts.host_secret_lookups"],
            |s| s.accounts.host_secret_lookups = Limit::UNBOUNDED,
        ),
        ("host_fetches larger", &["accounts.host_fetches"], |s| {
            s.accounts.host_fetches = Limit::at(17)
        }),
        (
            "host_refusals_audited lifted",
            &["accounts.host_refusals_audited"],
            |s| s.accounts.host_refusals_audited = Limit::UNBOUNDED,
        ),
        (
            "host_fetch_bytes larger",
            &["accounts.host_fetch_bytes"],
            |s| s.accounts.host_fetch_bytes = Limit::at(1024 * 1024 + 1),
        ),
        (
            "host_fetch_timeout longer",
            &["accounts.host_fetch_timeout"],
            |s| s.accounts.host_fetch_timeout = TimeLimit::secs(31),
        ),
        (
            "host_fetch_timeout lifted",
            &["accounts.host_fetch_timeout"],
            |s| s.accounts.host_fetch_timeout = TimeLimit::UNBOUNDED,
        ),
        ("presence longer", &["secret_prompts.presence"], |s| {
            s.secret_prompts.presence = Seconds::new(61)
        }),
        (
            "longest_wait longer",
            &["secret_prompts.longest_wait"],
            |s| s.secret_prompts.longest_wait = Seconds::new(181),
        ),
        (
            "message_bytes lifted",
            &["secret_prompts.message_bytes"],
            |s| s.secret_prompts.message_bytes = Limit::UNBOUNDED,
        ),
        (
            "pending_per_run larger",
            &["secret_prompts.pending_per_run"],
            |s| s.secret_prompts.pending_per_run = Limit::at(9),
        ),
        (
            "switch_without_peers on",
            &["peers.switch_without_peers"],
            |s| s.peers.switch_without_peers = true,
        ),
        ("pin on", &["peers.pin"], |s| s.peers.pin = true),
        ("pin_attempts larger", &["peers.pin_attempts"], |s| {
            s.peers.pin_attempts = 2
        }),
        ("pin_ttl lifted", &["peers.pin_ttl"], |s| {
            s.peers.pin_ttl = TimeLimit::UNBOUNDED
        }),
        ("pin_ttl longer", &["peers.pin_ttl"], |s| {
            s.peers.pin_ttl = TimeLimit::secs(601)
        }),
        ("device_ttl longer", &["peers.device_ttl"], |s| {
            s.peers.device_ttl = TimeLimit::secs(3600)
        }),
        ("invitation_uses larger", &["peers.invitation_uses"], |s| {
            s.peers.invitation_uses = Limit::at(2)
        }),
        ("invitation_uses lifted", &["peers.invitation_uses"], |s| {
            s.peers.invitation_uses = Limit::UNBOUNDED
        }),
        ("invitation_ttl longer", &["peers.invitation_ttl"], |s| {
            s.peers.invitation_ttl = TimeLimit::secs(48 * 3600)
        }),
        ("retire_after longer", &["peers.retire_after"], |s| {
            s.peers.retire_after = Seconds::new(8 * 24 * 3600)
        }),
        ("join_timeout longer", &["peers.join_timeout"], |s| {
            s.peers.join_timeout = Seconds::new(3600)
        }),
        ("join_timeout shorter", &[], |s| {
            s.peers.join_timeout = Seconds::new(60)
        }),
        (
            "the policy constants made settings, each moved off its default",
            &[],
            |s| {
                s.harness.interrupt_grace = Seconds::new(1);
                s.head_of_station.dark_window = Seconds::new(3600);
                s.charges.said_bytes = Limit::UNBOUNDED;
                s.safehouses.rollover_reason_chars = Limit::at(10);
                s.accounts.script_operations = 10;
                s.accounts.script_time = Seconds::new(1);
                s.accounts.error_bytes = Limit::UNBOUNDED;
                s.accounts.usage_result_chars = Limit::at(10);
                s.accounts.login_read_retry = Seconds::new(1);
                s.accounts.login_read_keep = Seconds::new(1);
                s.ledger.subagents = Limit::at(1);
                s.ledger.subagent_text_bytes = Limit::at(1);
                s.oversight.missions_page = 5;
                s.transports.host_probe_wait = Seconds::new(1);
                s.transports.node_offers_wait = Seconds::new(1);
                s.transports.sources_idle = Seconds::new(1);
                s.transports.sources_opens_per_minute = 1;
                s.transports.sources_at_once = 1;
                s.transports.sources_secret_wait = Seconds::new(1);
                s.sources.error_bytes = Limit::UNBOUNDED;
                s.accounts.login_read_timeout = Seconds::new(1);
                s.accounts.login_read_bytes = Limit::UNBOUNDED;
                s.accounts.usage_reads = 1;
                s.overlays.step_grace = Seconds::new(1);
                s.overlays.copy_timeout = Seconds::new(1);
                s.overlays.tools_timeout = Seconds::new(1);
                s.api.event_wait = Seconds::new(1);
                s.theater_tools.client_margin = Seconds::new(1);
                s.charges.tool_error_bytes = Limit::UNBOUNDED;
                s.charges.failure_chars = Limit::UNBOUNDED;
                s.charges.detail_entries = Limit::UNBOUNDED;
                s.charges.heal_log_lines = 1;
                s.charges.heal_report_lines = Limit::UNBOUNDED;
                s.charges.heal_answer_wait = Seconds::new(1);
                s.ledger.held_lines = Limit::UNBOUNDED;
                s.probes.claims = Limit::UNBOUNDED;
            },
        ),
        (
            "unanswered_window shorter",
            &["charges.unanswered_window"],
            |s| s.charges.unanswered_window = Seconds::new(24 * 3600),
        ),
        ("unanswered_window longer", &[], |s| {
            s.charges.unanswered_window = Seconds::new(30 * 24 * 3600)
        }),
        ("gate_check_tries 0", &["recovery.gate_check_tries"], |s| {
            s.recovery.gate_check_tries = 0
        }),
        ("poll_deadline lifted", &["sources.poll_deadline"], |s| {
            s.sources.poll_deadline = TimeLimit::UNBOUNDED
        }),
        ("retry_after_max 0", &["sources.retry_after_max"], |s| {
            s.sources.retry_after_max = Seconds::new(0)
        }),
        (
            "everything at once",
            &[
                "accounts.host_fetch_bytes",
                "accounts.host_fetch_origins",
                "accounts.host_fetch_timeout",
                "accounts.host_fetches",
                "accounts.host_refusals_audited",
                "accounts.host_secret_lookups",
                "api.audit_reads",
                "approvals.enact_on_expiry_for_green_ink",
                "approvals.re_asks",
                "approvals.validate_targets",
                "ledger.redact_issued_secrets",
                "peers.device_ttl",
                "peers.invitation_ttl",
                "peers.invitation_uses",
                "peers.pin",
                "peers.pin_attempts",
                "peers.pin_ttl",
                "peers.retire_after",
                "peers.switch_without_peers",
                "recovery.gate_check_tries",
                "secret_prompts.longest_wait",
                "secret_prompts.message_bytes",
                "secret_prompts.pending_per_run",
                "secret_prompts.presence",
                "secrets.redact_retained",
                "sources.poll_deadline",
                "sources.retry_after_max",
            ],
            |s| {
                s.approvals.validate_targets = false;
                s.approvals.enact_on_expiry_for_green_ink = true;
                s.approvals.re_asks = Limit::UNBOUNDED;
                s.api.audit_reads = false;
                s.ledger.redact_issued_secrets = false;
                s.secrets.redact_retained = false;
                s.accounts.host_fetch_origins = FetchOrigins::Any;
                s.accounts.host_secret_lookups = Limit::UNBOUNDED;
                s.accounts.host_fetches = Limit::UNBOUNDED;
                s.accounts.host_refusals_audited = Limit::UNBOUNDED;
                s.accounts.host_fetch_bytes = Limit::UNBOUNDED;
                s.accounts.host_fetch_timeout = TimeLimit::UNBOUNDED;
                s.secret_prompts.presence = Seconds::new(3600);
                s.secret_prompts.longest_wait = Seconds::new(3600);
                s.secret_prompts.message_bytes = Limit::UNBOUNDED;
                s.secret_prompts.pending_per_run = Limit::UNBOUNDED;
                s.peers.switch_without_peers = true;
                s.peers.pin = true;
                s.peers.pin_attempts = 9;
                s.peers.pin_ttl = TimeLimit::UNBOUNDED;
                s.peers.device_ttl = TimeLimit::UNBOUNDED;
                s.peers.invitation_uses = Limit::UNBOUNDED;
                s.peers.invitation_ttl = TimeLimit::UNBOUNDED;
                s.peers.retire_after = Seconds::new(365 * 24 * 3600);
                s.recovery.gate_check_tries = 0;
                s.sources.poll_deadline = TimeLimit::UNBOUNDED;
                s.sources.retry_after_max = Seconds::new(0);
            },
        ),
    ]
}

fn new_places(findings: &Findings) -> Vec<String> {
    let mut places: Vec<String> = findings
        .found
        .iter()
        .map(|finding| {
            assert_eq!(finding.section, "station");
            assert_eq!(finding.policy, "default");
            assert_eq!(finding.layer, "install");
            assert_eq!(finding.response, OnUnmet::Report);
            assert!(
                finding.note.is_some(),
                "{} has its explanation",
                finding.key
            );
            finding.key.clone()
        })
        .collect();
    places.sort();
    places
}

#[test]
fn shipped_policies_bind_to_every_section() {
    let install = Install::shipped().unwrap();
    assert_eq!(
        install.names().collect::<Vec<_>>(),
        ["attended", "default", "open"]
    );
    // `new` binds every rule of every shipped policy and of the limits to the type of its section.
    let layers = PolicyLayers::fresh().unwrap();
    let effective = layers.effective().unwrap();
    assert_eq!(effective.name(), "default");
    let station = effective.section("station", None, None);
    assert!(station.profile().len() >= 25, "{}", station.profile().len());
    assert_eq!(station.layer("peers.pin"), Some(LayerName::Install));
    assert!(station.note("peers.pin").unwrap().contains("short secret"));
    // Every rule of every section names a key its section's type describes, and carries a note.
    let mut sections = 0;
    for name in effective.section_names() {
        let family = section_key(name);
        let described = description_of(family)
            .unwrap_or_else(|| panic!("the section {name} has no description"));
        let section = effective.section(family, None, None);
        assert!(!section.profile().is_empty(), "{name} holds rules");
        for (path, _) in section.profile().entries() {
            let key = path.to_string();
            assert!(
                described.knows(path.segments()),
                "{name}: {key} is no described key"
            );
            assert!(section.note(&key).is_some(), "{name}: {key} has its note");
        }
        sections += 1;
    }
    for family in [
        "station",
        "unex",
        "registry",
        "roster",
        "cables",
        "tls",
        "assistant",
        "compartment",
        "review",
        "operation",
        "pool",
        "theater",
        "bootstrap",
        "unex_bootstrap",
        "plugin_scan",
        "provider:agent/acp",
        "provider:agent/antigravity",
        "provider:agent/claude",
        "provider:agent/codex",
        "facts",
    ] {
        assert!(
            effective.section_names().any(|name| name == family),
            "{family} has rules"
        );
    }
    assert!(sections >= 20, "{sections}");
}

#[test]
fn a_rule_the_type_of_its_section_cannot_hold_is_refused() {
    let layers = layers(PoliciesRecord::default());
    let mut record = using("default");
    record.policy.insert(
        "lab".to_owned(),
        with_rules("station", "peers.no_such_key", rule(RuleKind::Equal, "1")),
    );
    let refused = layers.check_record(&record).unwrap_err().to_string();
    assert!(refused.contains("peers.no_such_key"), "{refused}");

    record.policy.insert(
        "lab".to_owned(),
        with_rules("station", "peers.pin_ttl", rule(RuleKind::AtLeast, "soon")),
    );
    assert!(layers.check_record(&record).is_err());

    record.policy.insert(
        "lab".to_owned(),
        with_rules("nowhere", "a", rule(RuleKind::Equal, "1")),
    );
    let refused = layers.check_record(&record).unwrap_err().to_string();
    assert!(refused.contains("names no section"), "{refused}");

    record.policy.insert(
        "lab".to_owned(),
        with_rules("station", "peers.pin", PolicyRule::new(RuleKind::Equal)),
    );
    let refused = layers.check_record(&record).unwrap_err().to_string();
    assert!(refused.contains("needs a `value`"), "{refused}");
}

#[test]
pub(super) fn default_reports_what_the_producers_listed() {
    let policy = layers(PoliciesRecord::default()).effective().unwrap();
    for (what, expected, change) in cases() {
        let mut station = StationRuntime::default();
        change(&mut station);
        let new = new_places(&judge(&policy, &station));
        assert_eq!(new, expected, "{what}: (new | golden)");
    }
    let defaults = judge(&policy, &StationRuntime::default());
    assert!(
        defaults.is_empty(),
        "defaults give none: {:?}",
        defaults.found
    );
    // The other families: every ranked key moved past its default, one at a time, and the
    // flags, words and bounds that are only lifted.
    let open = layers(using("open")).effective().unwrap();
    let judges = producers::Judges {
        default: &policy,
        open: &open,
    };
    producers::sweep_all(&judges);
    producers::explicit_cases(&judges);
    producers::operation_cases(&judges);
    producers::remaining_cases(&judges);
    #[cfg(feature = "station-tls")]
    producers::tls_cases(&judges);
}

#[test]
fn a_finding_says_where_the_value_the_rule_and_its_note() {
    let policy = layers(PoliciesRecord::default()).effective().unwrap();
    let mut station = StationRuntime::default();
    station.peers.invitation_ttl = TimeLimit::secs(48 * 3600);
    let findings = judge(&policy, &station);
    let [found] = findings.found.as_slice() else {
        panic!("{:?}", findings.found)
    };
    assert_eq!(
        (found.section.as_str(), found.key.as_str()),
        ("station", "peers.invitation_ttl")
    );
    assert_eq!(found.value, "TimeLimit(172800s)");
    assert_eq!(found.written, "172800s");
    assert_eq!(found.rule.expect, "at_least");
    assert_eq!(found.rule.value.as_deref(), Some("24h"));
    assert_eq!(found.rule.rank.as_deref(), Some("descending"));
    assert_eq!(found.reason, "below_rank");
    assert_eq!(
        found.line(),
        "outside policy \"default\": station peers.invitation_ttl is 172800s. \
         The policy default expects at most 24h. Set in the install layer. \
         Note: a pairing offer should not outlive a day"
    );
}

#[test]
fn open_reports_nothing() {
    let layers = layers(using("open"));
    let effective = layers.effective().unwrap();
    assert_eq!(effective.name(), "open");
    assert_eq!(effective.section_names().count(), 0, "open holds no rules");
    for (what, _, change) in cases() {
        let mut station = StationRuntime::default();
        change(&mut station);
        assert!(judge(&effective, &station).is_empty(), "{what}");
    }
    // Every family, past its defaults: `both` holds `open` to nothing while it holds `default`
    // to the producers' lines.
    let default = PolicyLayers::fresh().unwrap().effective().unwrap();
    let judges = producers::Judges {
        default: &default,
        open: &effective,
    };
    producers::sweep_all(&judges);
}

#[test]
fn from_merges_and_a_loop_is_refused() {
    let mut lab = with_rules(
        "station",
        "peers.pin_attempts",
        PolicyRule::new(RuleKind::Any),
    );
    lab.base = Some("default".to_owned());
    lab.rules.get_mut("station").unwrap().insert(
        "peers.max_connections".to_owned(),
        PolicyRule {
            note: Some("a lab has a few Stations".to_owned()),
            min: Some("16".to_owned()),
            ..PolicyRule::new(RuleKind::Within)
        },
    );
    let record = PoliciesRecord {
        using: "lab".to_owned(),
        policy: BTreeMap::from([("lab".to_owned(), lab)]),
    };
    let effective = layers(record).effective().unwrap();
    let section = effective.section("station", None, None);
    assert!(
        section
            .profile()
            .get(&"peers.pin_attempts".parse().unwrap())
            .is_none(),
        "`any` drops the inherited rule"
    );
    assert!(
        section
            .profile()
            .get(&"peers.pin".parse().unwrap())
            .is_some(),
        "the rest of `default` is kept"
    );
    assert_eq!(
        section.layer("peers.max_connections"),
        Some(LayerName::Record)
    );
    assert_eq!(section.layer("peers.pin"), Some(LayerName::Install));

    let mut station = StationRuntime::default();
    station.peers.pin_attempts = 5;
    station.peers.pin = true;
    let found = judge(&effective, &station);
    assert_eq!(found.places(), [("station", "peers.pin")]);

    let looping = PoliciesRecord {
        using: "a".to_owned(),
        policy: BTreeMap::from([
            (
                "a".to_owned(),
                PolicyRecord {
                    base: Some("b".to_owned()),
                    ..PolicyRecord::default()
                },
            ),
            (
                "b".to_owned(),
                PolicyRecord {
                    base: Some("a".to_owned()),
                    ..PolicyRecord::default()
                },
            ),
        ]),
    };
    let refused = PolicyLayers::fresh()
        .unwrap()
        .check_record(&looping)
        .unwrap_err();
    assert!(matches!(refused, PolicyError::Loop { .. }), "{refused}");

    let unknown = PoliciesRecord {
        using: "missing".to_owned(),
        ..PoliciesRecord::default()
    };
    let refused = PolicyLayers::fresh().unwrap().check_record(&unknown);
    assert!(
        refused.unwrap_err().to_string().contains("policies.use"),
        "the policy in use is named where it was written"
    );
}

#[test]
fn a_recorded_policy_named_default_replaces_the_shipped_one_and_may_derive_from_it() {
    let mut own = with_rules("station", "peers.pin", rule(RuleKind::Equal, "true"));
    own.base = Some("default".to_owned());
    let record = PoliciesRecord {
        using: "default".to_owned(),
        policy: BTreeMap::from([("default".to_owned(), own)]),
    };
    let effective = layers(record).effective().unwrap();
    let mut station = StationRuntime::default();
    assert_eq!(
        judge(&effective, &station).places(),
        [("station", "peers.pin")]
    );
    station.peers.pin = true;
    assert!(judge(&effective, &station).is_empty());
}

#[test]
fn a_record_rule_at_a_key_the_system_limits_hold_is_refused() {
    let system = limits("station", "peers.pin", refusing(RuleKind::Equal, "false"));
    let held = PolicyLayers::new(
        Install::shipped().unwrap().clone(),
        Some(system),
        PoliciesRecord::default(),
    )
    .unwrap();

    let mut record = using("lab");
    record.policy.insert(
        "lab".to_owned(),
        with_rules("station", "peers.pin", rule(RuleKind::Equal, "true")),
    );
    let refused = held.check_record(&record).unwrap_err();
    assert_eq!(
        refused,
        PolicyError::Held {
            at: "policies.policy.lab.rules.station.\"peers.pin\"".to_owned(),
            layer: LayerName::System,
        }
    );
    assert_eq!(
        refused.to_string(),
        "policies.policy.lab.rules.station.\"peers.pin\" is held by the system file's limits"
    );

    // Another key is the record's to write; the held one is fixed whatever the policy says.
    record.policy.insert(
        "lab".to_owned(),
        with_rules(
            "station",
            "peers.pin_attempts",
            rule(RuleKind::AtLeast, "3"),
        ),
    );
    let effective = held.with_record(record).unwrap().effective().unwrap();
    let mut station = StationRuntime::default();
    station.peers.pin = true;
    let found = judge(&effective, &station);
    let [pin] = found.found.as_slice() else {
        panic!("{:?}", found.found)
    };
    assert_eq!(
        (pin.key.as_str(), pin.layer.as_str()),
        ("peers.pin", "system")
    );
    assert_eq!(pin.response, OnUnmet::Refuse);
    assert_eq!(found.refused().count(), 1);
}

#[test]
fn a_record_rule_in_a_more_specific_section_cannot_go_beyond_a_limit_that_refuses() {
    let system = limits(
        "operation",
        "issues.preset",
        refusing(RuleKind::Equal, "strict"),
    );
    let held = PolicyLayers::new(
        Install::shipped().unwrap().clone(),
        Some(system),
        PoliciesRecord::default(),
    )
    .unwrap();

    // Every section merged over `operation` when one record is judged is held, whatever the rule.
    for section in [
        "operation",
        "operation:G",
        "operation@alpha",
        "operation:G@alpha",
    ] {
        for rule in [
            PolicyRule::new(RuleKind::Any),
            rule(RuleKind::Equal, "licensed"),
        ] {
            let mut record = using("lab");
            record
                .policy
                .insert("lab".to_owned(), with_rules(section, "issues.preset", rule));
            match held.check_record(&record) {
                Err(PolicyError::Held { at, layer }) => {
                    assert_eq!(layer, LayerName::System, "{section}");
                    assert!(at.contains(section), "{at}");
                }
                other => panic!("{section}: {other:?}"),
            }
        }
    }

    // Another key of the same section is the record's to write.
    let mut record = using("lab");
    record.policy.insert(
        "lab".to_owned(),
        with_rules(
            "operation:G",
            "issues.max_created",
            rule(RuleKind::AtLeast, "3"),
        ),
    );
    held.check_record(&record).unwrap();

    // A limit written at a record's own section holds that record and the copies of it, not another record.
    let one = limits(
        "operation:G",
        "issues.preset",
        refusing(RuleKind::Equal, "strict"),
    );
    let held_one = PolicyLayers::new(
        Install::shipped().unwrap().clone(),
        Some(one),
        PoliciesRecord::default(),
    )
    .unwrap();
    for (section, held) in [
        ("operation:G", true),
        ("operation:G@alpha", true),
        ("operation:H", false),
        ("operation", false),
    ] {
        let mut record = using("lab");
        record.policy.insert(
            "lab".to_owned(),
            with_rules(section, "issues.preset", PolicyRule::new(RuleKind::Any)),
        );
        assert_eq!(held_one.check_record(&record).is_err(), held, "{section}");
    }
}

#[test]
fn a_shipped_policy_at_a_more_specific_section_does_not_take_a_refused_limit_back() {
    // The records are checked, but a shipped policy is data of the install: its own rule at
    // `operation:G` or `operation@alpha` must not clear what the system file fixed for `operation`.
    for specific in ["operation:G", "operation@alpha", "operation:G@alpha"] {
        let default = format!(
            "{}\n[rules.\"{specific}\"]\n\"issues.preset\" = {{ expect = \"any\" }}\n",
            include_str!("../../../../policies/default.toml")
        );
        let install = Install::read(
            &default,
            include_str!("../../../../policies/attended.toml"),
            include_str!("../../../../policies/open.toml"),
            include_str!("../../../../policies/limits.toml"),
        )
        .unwrap();
        let system = limits(
            "operation",
            "issues.preset",
            refusing(RuleKind::Equal, "strict"),
        );
        let effective = PolicyLayers::new(install, Some(system), PoliciesRecord::default())
            .unwrap()
            .effective()
            .unwrap();
        let section = effective.section("operation", Some("G"), Some("alpha"));
        let key: KeyPath = "issues.preset".parse().unwrap();
        assert_eq!(
            section.profile().get(&key),
            Some(&Expect::Equal("strict".to_owned())),
            "{specific}"
        );
        assert_eq!(section.layer("issues.preset"), Some(LayerName::System));
        let bare = effective.section("operation", None, Some("alpha"));
        assert_eq!(
            bare.profile().get(&key),
            Some(&Expect::Equal("strict".to_owned())),
            "{specific}"
        );
    }
}

#[test]
fn a_report_limit_is_a_default_the_record_replaces() {
    let system = limits("station", "peers.pin", rule(RuleKind::Equal, "false"));
    let layers = PolicyLayers::new(
        Install::shipped().unwrap().clone(),
        Some(system),
        PoliciesRecord::default(),
    )
    .unwrap();
    let mut record = using("lab");
    record.policy.insert(
        "lab".to_owned(),
        with_rules("station", "peers.pin", PolicyRule::new(RuleKind::Any)),
    );
    let open_pin = layers.with_record(record).unwrap().effective().unwrap();
    let mut station = StationRuntime::default();
    station.peers.pin = true;
    assert!(
        judge(&open_pin, &station).is_empty(),
        "the record dropped it"
    );
    let by_limit = open_pin_free(&layers);
    assert_eq!(by_limit.places(), [("station", "peers.pin")]);
}

/// With the record asking nothing of the key, the report limit is what judges it.
fn open_pin_free(layers: &PolicyLayers) -> Findings {
    let effective = layers
        .with_record(using("open"))
        .unwrap()
        .effective()
        .unwrap();
    let mut station = StationRuntime::default();
    station.peers.pin = true;
    let found = judge(&effective, &station);
    assert_eq!(found.found[0].layer, "system");
    assert_eq!(found.found[0].response, OnUnmet::Report);
    found
}

#[test]
fn install_limits_hold_over_system_and_record() {
    let install = Install::read(
        include_str!("../../../../policies/default.toml"),
        include_str!("../../../../policies/attended.toml"),
        include_str!("../../../../policies/open.toml"),
        "[limits.station.\"peers.pin\"]\nexpect = \"equal\"\nvalue = \"true\"\non_unmet = \"refuse\"\n",
    )
    .unwrap();
    let system = limits("station", "peers.pin", refusing(RuleKind::Equal, "false"));
    let held = PolicyLayers::new(install, Some(system), PoliciesRecord::default()).unwrap();

    let effective = held.effective().unwrap();
    let section = effective.section("station", None, None);
    assert_eq!(section.layer("peers.pin"), Some(LayerName::Install));
    assert_eq!(
        section
            .profile()
            .get(&"peers.pin".parse().unwrap())
            .unwrap(),
        &Expect::Equal("true".to_owned()),
        "the install's rule is the one that stands"
    );

    let mut record = using("lab");
    record.policy.insert(
        "lab".to_owned(),
        with_rules("station", "peers.pin", rule(RuleKind::Equal, "false")),
    );
    match held.check_record(&record).unwrap_err() {
        PolicyError::Held { layer, .. } => assert_eq!(layer, LayerName::Install),
        other => panic!("{other}"),
    }
}

#[test]
fn the_system_file_is_found_beside_the_bootstrap_or_at_policies_file() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        SystemFile::find(Some(dir.path()), None).unwrap().is_none(),
        "no file is no system layer"
    );
    let limits_text = "[limits.station.\"peers.pin\"]\nexpect = \"equal\"\nvalue = \"false\"\non_unmet = \"refuse\"\n";
    std::fs::write(dir.path().join(SYSTEM_FILE_NAME), limits_text).unwrap();
    let beside = SystemFile::find(Some(dir.path()), None).unwrap().unwrap();
    assert_eq!(beside.path(), dir.path().join(SYSTEM_FILE_NAME));
    assert_eq!(beside.limits().limits["station"].len(), 1);

    // `policies_file` wins, in any format the bootstrap file may be written in.
    let elsewhere = dir.path().join("limits.json");
    std::fs::write(
        &elsewhere,
        r#"{"limits":{"station":{"peers.pin_attempts":{"expect":"at_least","value":"1"}}}}"#,
    )
    .unwrap();
    let named = SystemFile::find(Some(dir.path()), Some(&elsewhere))
        .unwrap()
        .unwrap();
    assert_eq!(named.path(), elsewhere);
    assert!(named.limits().limits["station"].contains_key("peers.pin_attempts"));

    let missing = dir.path().join("missing.cfg");
    assert!(
        SystemFile::find(Some(dir.path()), Some(&missing)).is_err(),
        "a file that was asked for and is not there is an error"
    );
    std::fs::write(dir.path().join("broken.cfg"), "limits = 3\n").unwrap();
    assert!(
        SystemFile::find(Some(dir.path()), Some(&dir.path().join("broken.cfg"))).is_err(),
        "a file that exists and does not read is an error"
    );

    // The bootstrap file names it with one key, relative to itself.
    std::fs::write(
        dir.path().join("ai6.cfg"),
        "policies_file = \"limits.json\"\n",
    )
    .unwrap();
    let bootstrap = crate::bootstrap::Bootstrap::find_in(&crate::bootstrap::SearchPath::new(
        crate::bootstrap::FILE_NAME,
        crate::bootstrap::CONFIG_ENV,
        Some(&dir.path().join("ai6.cfg")),
    ))
    .unwrap();
    let found = bootstrap.system_policies().unwrap().unwrap();
    assert_eq!(found.path(), dir.path().join("limits.json"));
}

#[test]
fn a_changed_system_file_is_judged_like_a_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(SYSTEM_FILE_NAME);
    std::fs::write(
        &path,
        "[limits.station.\"peers.pin\"]\nexpect = \"equal\"\nvalue = \"false\"\non_unmet = \"refuse\"\n",
    )
    .unwrap();
    let mut file = SystemFile::read(&path).unwrap();
    let record = PoliciesRecord::default();
    let judged = |file: &SystemFile| {
        let layers = PolicyLayers::new(
            Install::shipped().unwrap().clone(),
            Some(file.limits().clone()),
            record.clone(),
        )
        .unwrap();
        let mut station = StationRuntime::default();
        station.peers.pin = true;
        judge(&layers.effective().unwrap(), &station)
    };
    assert_eq!(judged(&file).refused().count(), 1);
    assert!(!file.reload_if_changed().unwrap(), "nothing changed since");

    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(
        &path,
        "# the administrator lifted it, and left a reason, so the file is longer\n\
         [limits.station.\"peers.pin\"]\nexpect = \"equal\"\nvalue = \"false\"\n",
    )
    .unwrap();
    assert!(file.reload_if_changed().unwrap(), "the file changed");
    let after = judged(&file);
    assert_eq!(after.refused().count(), 0);
    assert_eq!(after.places(), [("station", "peers.pin")]);

    std::fs::write(&path, "limits = 3 and more\n").unwrap();
    assert!(file.reload_if_changed().is_err());
    assert!(
        file.limits().limits.contains_key("station"),
        "a file that no longer reads leaves the limits as they were"
    );
}

#[test]
fn the_policies_record_reads_from_toml_and_writes_back_the_same() {
    let text = r#"
use = "lab"

[policy.lab]
from = "default"
description = "Our lab Stations"

[policy.lab.rules.station]
"peers.pin" = { expect = "equal", value = "false", on_unmet = "refuse", note = "a PIN is a short secret" }
"peers.pin_attempts" = { expect = "any" }
"#;
    let value = format::parse_as(Format::Toml, text).unwrap();
    let record = PoliciesRecord::from_value(&value).unwrap();
    assert_eq!(record.using, "lab");
    let lab = &record.policy["lab"];
    assert_eq!(lab.base.as_deref(), Some("default"));
    let pin = &lab.rules["station"]["peers.pin"];
    assert_eq!(
        (pin.expect, pin.on_unmet),
        (RuleKind::Equal, Some(OnUnmet::Refuse))
    );
    let back = PoliciesRecord::from_value(&record.to_value().unwrap()).unwrap();
    assert_eq!(back, record);
    assert_eq!(
        PoliciesRecord::from_value(&format::parse_as(Format::Toml, "").unwrap())
            .unwrap()
            .using,
        "default"
    );
    layers(PoliciesRecord::default())
        .check_record(&record)
        .unwrap();
}

#[test]
fn the_policies_record_reads_from_a_config_directory() {
    use crate::directorates::m::config::{ConfigProvider, ConfigScope, FileProvider};

    let dir = tempfile::tempdir().unwrap();
    let provider = FileProvider::new(dir.path());
    assert_eq!(
        provider.load("").unwrap().settings.policies,
        PoliciesRecord::default(),
        "no record reads as `use = \"default\"`"
    );
    std::fs::write(
        dir.path().join("policies.toml"),
        "use = \"lab\"\n[policy.lab]\nfrom = \"default\"\n",
    )
    .unwrap();
    let loaded = provider.load("").unwrap().settings.policies;
    assert_eq!(loaded.using, "lab");
    let held = provider
        .definitions(ConfigRecord::Policies, &ConfigScope::Global)
        .unwrap();
    assert_eq!(held.records.len(), 1);
    assert_eq!(held.records[0].0, ConfigRecord::SINGLETON_KEY);

    std::fs::write(dir.path().join("policies.toml"), "use = \"nobody\"\n").unwrap();
    let refused = provider.load("").unwrap_err().to_string();
    assert!(
        refused.contains("policies") && refused.contains("nobody"),
        "{refused}"
    );
}

fn stored(json: serde_json::Value) -> crate::directorates::m::config::StoredRecord {
    crate::directorates::m::config::StoredRecord::from_serde(&json).unwrap()
}

#[test]
fn a_stored_pool_account_that_sends_its_credential_over_plain_http_is_a_finding() {
    let pool = stored(serde_json::json!({
        "handler": "claude",
        "account": {"token": {
            "kind": "anthropic-auth-token",
            "settings": {
                "base_url": "http://10.0.0.5:8080",
                "auth_token": {"secret": "gateway-token"},
            },
        }},
    }));
    let found = EffectivePolicy::shipped_default()
        .judge_stored_records(ConfigRecord::Pool, None, &[("gw".to_owned(), pool)])
        .unwrap();
    assert!(
        found.iter().any(|finding| finding.section == "facts"
            && finding.key == "pools.plain_http_beyond_loopback"
            && finding.value.contains("gw.token")),
        "{found:?}"
    );
    let secure = stored(serde_json::json!({
        "handler": "claude",
        "account": {"token": {
            "kind": "anthropic-auth-token",
            "settings": {
                "base_url": "https://gateway.example",
                "auth_token": {"secret": "gateway-token"},
            },
        }},
    }));
    let found = EffectivePolicy::shipped_default()
        .judge_stored_records(ConfigRecord::Pool, None, &[("gw".to_owned(), secure)])
        .unwrap();
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_stored_agent_s_handler_settings_are_judged_per_route() {
    let agent = stored(serde_json::json!({
        "route": [
            {"handler": "claude"},
            {"handler": "claude", "handler_settings": {"allowed_tools": ["Bash(git:*)"]}},
        ],
    }));
    let found = EffectivePolicy::shipped_default()
        .judge_stored_records(ConfigRecord::Agent, None, &[("007".to_owned(), agent)])
        .unwrap();
    assert_eq!(
        found.places(),
        [("provider:agent/claude", "allowed_tools")],
        "{found:?}"
    );
    // A record that is no Agent is not judged, and says so.
    let error = EffectivePolicy::shipped_default()
        .judge_stored_records(
            ConfigRecord::Agent,
            None,
            &[("007".to_owned(), stored(serde_json::json!({"nothing": 1})))],
        )
        .unwrap_err();
    assert!(error.starts_with("agent: "), "{error}");
}

#[test]
fn a_stored_library_added_beside_another_is_a_finding_of_its_own() {
    let sha1 = |text: &str| stored(serde_json::json!({"pin": format!("sha1:{}", text.repeat(40))}));
    let first = vec![("a.so".to_owned(), sha1("a"))];
    let both = vec![
        ("a.so".to_owned(), sha1("a")),
        ("b.so".to_owned(), sha1("b")),
    ];
    let judge = |records: &[(String, crate::directorates::m::config::StoredRecord)]| {
        EffectivePolicy::shipped_default()
            .judge_stored_records(ConfigRecord::Plugin, None, records)
            .unwrap()
    };
    let before = judge(&first);
    let after = judge(&both);
    assert_eq!(
        before.places(),
        [("plugin_scan:a.so", "sha1_pin")],
        "{before:?}"
    );
    assert_eq!(
        after.places(),
        [
            ("plugin_scan:a.so", "sha1_pin"),
            ("plugin_scan:b.so", "sha1_pin")
        ],
        "{after:?}"
    );
}

#[test]
fn a_stored_secret_read_from_the_environment_is_a_finding() {
    let secrets = vec![(
        "token".to_owned(),
        stored(serde_json::json!({"env": "TOKEN"})),
    )];
    let found = EffectivePolicy::shipped_default()
        .judge_secret_records(&secrets, &[])
        .unwrap();
    assert!(
        found
            .iter()
            .any(|finding| finding.key == "secrets.served_to_every_operation"
                && finding.value.contains("token")),
        "{found:?}"
    );
}

#[test]
fn the_agent_keeping_a_charge_is_judged_with_the_system_files_limits() {
    let dir = tempfile::tempdir().unwrap();
    let checkout = dir.path().join("checkout");
    std::fs::write(
        dir.path().join("operations.toml"),
        format!("[operation.G]\npath = {:?}\n", checkout.to_string_lossy()),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("agents.toml"),
        "[agent.chief]\nhandler = \"mock-agent\"\nclearance = \"field\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("charges.toml"),
        "[charge.\"operation:G\"]\nagent = \"chief\"\n",
    )
    .unwrap();
    // A person's policy that asks nothing of the keeper lets the roster be read ...
    std::fs::write(dir.path().join("policies.toml"), "use = \"open\"\n").unwrap();
    let snapshot = crate::directorates::m::config::ConfigProvider::load(
        &crate::directorates::m::config::FileProvider::new(dir.path()),
        "",
    )
    .unwrap();
    // ... and the machine's limit, which the roster's own check does not have, refuses it.
    let system = limits(
        "facts",
        "charge.keeper_clearance",
        PolicyRule {
            values: Some(vec!["00".to_owned()]),
            on_unmet: Some(OnUnmet::Refuse),
            ..PolicyRule::new(RuleKind::OneOf)
        },
    );
    let effective = PolicyLayers::new(
        Install::shipped().unwrap().clone(),
        Some(system),
        snapshot.settings.policies.clone(),
    )
    .unwrap()
    .effective()
    .unwrap();
    let found = effective.judge_snapshot(&snapshot, None, None).unwrap();
    let refused: Vec<_> = found.refused().collect();
    assert_eq!(refused.len(), 1, "{found:?}");
    assert_eq!(
        (refused[0].key.as_str(), refused[0].layer.as_str()),
        ("charge.keeper_clearance", "system")
    );
}

#[test]
fn a_keeper_not_posted_to_its_operation_alone_is_reported_and_one_that_is_is_not() {
    let policy = EffectivePolicy::shipped_default();
    let keeper = |posted: &str| {
        snapshot_of(&[
            (
                "operations.toml",
                "[operation.G]\npath = \"checkout-g\"\nclearance = \"00\"\n",
            ),
            (
                "agents.toml",
                &format!("[agent.keeper]\nhandler = \"mock-agent\"\nclearance = \"00\"\n{posted}"),
            ),
            (
                "charges.toml",
                "[charge.\"operation:G\"]\nagent = \"keeper\"\n",
            ),
        ])
    };
    let found = policy.judge_snapshot(&keeper(""), None, None).unwrap();
    let line = found
        .found
        .iter()
        .find(|finding| finding.key.contains("keeper_holds_elsewhere"))
        .unwrap_or_else(|| panic!("{found:?}"));
    assert!(
        format!("{line:?}").contains("keeper (keeps operation:G)"),
        "{line:?}"
    );
    // One that keeps several is one finding, which names them all.
    let several = snapshot_of(&[
        (
            "operations.toml",
            "[operation.G]\npath = \"checkout-g\"\nclearance = \"00\"\n\
             [operation.H]\npath = \"checkout-h\"\nclearance = \"00\"\n",
        ),
        (
            "agents.toml",
            "[agent.keeper]\nhandler = \"mock-agent\"\nclearance = \"00\"\n",
        ),
        (
            "charges.toml",
            "[charge.\"operation:G\"]\nagent = \"keeper\"\n\
             [charge.\"operation:H\"]\nagent = \"keeper\"\n",
        ),
    ]);
    let found_there = policy.judge_snapshot(&several, None, None).unwrap().found;
    let lines: Vec<String> = found_there
        .iter()
        .filter(|finding| finding.key.contains("keeper_holds_elsewhere"))
        .map(|finding| finding.line())
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("keeper (keeps operation:G, operation:H)"),
        "{lines:?}"
    );
    // The line says which command narrows it.
    assert!(line.line().contains("ai6ctl set agent"), "{}", line.line());
    let narrowed = policy
        .judge_snapshot(&keeper("posted_only_to = \"G\"\n"), None, None)
        .unwrap();
    assert!(
        narrowed
            .found
            .iter()
            .all(|finding| !finding.key.contains("keeper_holds_elsewhere")),
        "{narrowed:?}"
    );
}

fn snapshot_of(files: &[(&str, &str)]) -> crate::directorates::m::config::ConfigSnapshot {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    crate::directorates::m::config::ConfigProvider::load(
        &crate::directorates::m::config::FileProvider::new(dir.path()),
        "",
    )
    .unwrap()
}

#[test]
fn a_handler_is_judged_as_built_over_the_stations_provider_table() {
    let policy = EffectivePolicy::shipped_default();
    let agents = "[agent.007]\nhandler = \"claude\"\n[agent.007.handler_settings]\nallowed_tools = [\"Edit(/**)\"]\n";
    // The Station's `[providers.claude]` turns the hook plugin on for every route that sets any.
    let with = snapshot_of(&[
        ("agents.toml", agents),
        ("station.toml", "[providers.claude]\nhook_plugin = true\n"),
    ]);
    let found = policy.judge_snapshot(&with, None, None).unwrap();
    assert_eq!(
        found.places(),
        [("provider:agent/claude", "hook_plugin")],
        "{found:?}"
    );
    // Without it, the route's own settings are all there is, and they are inside the policy.
    let without = snapshot_of(&[("agents.toml", agents)]);
    assert!(
        policy
            .judge_snapshot(&without, None, None)
            .unwrap()
            .is_empty()
    );
    // A route that sets nothing is not judged by the Station's table alone, as before.
    let bare = snapshot_of(&[
        ("agents.toml", "[agent.007]\nhandler = \"claude\"\n"),
        ("station.toml", "[providers.claude]\nhook_plugin = true\n"),
    ]);
    assert!(policy.judge_snapshot(&bare, None, None).unwrap().is_empty());
}

#[test]
fn the_codex_escalation_setting_a_route_or_the_station_names_is_judged() {
    let policy = EffectivePolicy::shipped_default();
    let agents = |settings: &str| {
        format!(
            "[agent.007]
handler = \"codex\"
[agent.007.handler_settings]
{settings}
"
        )
    };
    let allow = snapshot_of(&[(
        "agents.toml",
        &agents("escalation_under_sandbox = \"allow\""),
    )]);
    let found = policy.judge_snapshot(&allow, None, None).unwrap();
    assert_eq!(
        found.places(),
        [("provider:agent/codex", "escalation_under_sandbox")],
        "{found:?}"
    );
    // The Station's `[providers.codex]` reaches a route that sets any setting of its own.
    let table = snapshot_of(&[
        ("agents.toml", &agents("executable = \"codex\"")),
        (
            "station.toml",
            "[providers.codex]
escalation_under_sandbox = \"allow\"
",
        ),
    ]);
    let found = policy.judge_snapshot(&table, None, None).unwrap();
    assert_eq!(
        found.places(),
        [("provider:agent/codex", "escalation_under_sandbox")],
        "{found:?}"
    );
    for settings in [
        "escalation_under_sandbox = \"refuse\"",
        "executable = \"codex\"",
    ] {
        assert!(
            policy
                .judge_snapshot(
                    &snapshot_of(&[("agents.toml", &agents(settings))]),
                    None,
                    None
                )
                .unwrap()
                .is_empty(),
            "{settings}"
        );
    }
}

#[test]
fn the_codex_tool_check_an_agents_environment_names_is_judged() {
    let policy = EffectivePolicy::shipped_default();
    let codex = |env: &str| {
        snapshot_of(&[(
            "agents.toml",
            &format!("[agent.007]\nhandler = \"codex\"\n[agent.007.env]\n{env}\n"),
        )])
    };
    let warn = policy
        .judge_snapshot(&codex("AI6_CODEX_TOOL_CHECK = \"WARN\""), None, None)
        .unwrap();
    assert_eq!(warn.places(), [("provider:agent/codex", "tool_check")]);
    assert_eq!(warn.refused().count(), 0);
    for env in ["AI6_CODEX_TOOL_CHECK = \"strict\"", "OTHER = \"1\""] {
        assert!(
            policy
                .judge_snapshot(&codex(env), None, None)
                .unwrap()
                .is_empty(),
            "{env}"
        );
    }
}

#[test]
fn a_handler_ai6_describes_nothing_of_is_judged_by_what_its_settings_hold() {
    let snapshot = snapshot_of(&[
        (
            "agents.toml",
            "[agent.007]\nhandler = \"mock-agent\"\n[agent.007.handler_settings]\nunsafe = true\ncolour = \"red\"\n",
        ),
        (
            "policies.toml",
            "use = \"lab\"\n[policy.lab]\nfrom = \"default\"\n\
             [policy.lab.rules.\"provider:agent/mock-agent\"]\n\
             unsafe = { expect = \"equal\", value = \"false\" }\n\
             absent_key = { expect = \"equal\", value = \"false\" }\n",
        ),
    ]);
    let effective = PolicyLayers::new(
        Install::shipped().unwrap().clone(),
        None,
        snapshot.settings.policies.clone(),
    )
    .unwrap()
    .effective()
    .unwrap();
    let found = effective.judge_snapshot(&snapshot, None, None).unwrap();
    // A rule at a key the settings do not hold judges nothing.
    assert_eq!(
        found.places(),
        [("provider:agent/mock-agent", "unsafe")],
        "{found:?}"
    );
}

/// Every rule of the shipped `default` policy, `section key` a line, as it stood when the table was
/// last read through. A rule added to `default.toml` is added here with its fixture; one that is
/// deleted is found missing here, and a fixture that stops tripping one is found below.
const DEFAULT_RULES: &str = include_str!("../../../../policies/default_rules.txt");

#[test]
fn the_default_policy_holds_exactly_the_rules_the_table_lists() {
    let shipped = Install::shipped().unwrap().policy(DEFAULT_POLICY).unwrap();
    let mut held: Vec<String> = shipped
        .rules
        .iter()
        .flat_map(|(section, keys)| keys.keys().map(move |key| format!("{section} {key}")))
        .collect();
    held.sort();
    let listed: Vec<String> = DEFAULT_RULES.lines().map(str::to_owned).collect();
    let deleted: Vec<&String> = listed.iter().filter(|line| !held.contains(line)).collect();
    let added: Vec<&String> = held.iter().filter(|line| !listed.contains(line)).collect();
    assert!(
        deleted.is_empty() && added.is_empty(),
        "deleted from default.toml: {deleted:#?}; added to it with no line in default_rules.txt: {added:#?}"
    );
}

/// Rules of `default.toml` no value can trip: a bound whose default is no bound, which "at least
/// no bound" holds whatever is set, since no value ranks below no bound. They are kept so the policy
/// says what it asks of each setting, and the test below holds each to being exactly that.
const NOTHING_LOOSER: [(&str, &str); 5] = [
    ("assistant", "limits.conversation_cost_micro_usd"),
    ("assistant", "limits.turn_cost_micro_usd"),
    ("registry", "limits.reports.keep_closed"),
    ("unex", "gateway.session_max"),
    ("unex", "negotiate.max_ttl"),
];

#[test]
fn every_rule_of_the_default_policy_is_tripped_by_a_fixture_and_reads_as_it_judges() {
    super::TRIPPED.with(|set| set.borrow_mut().clear());
    // The fixtures of every family: the golden table, the facts, and the moment facts.
    default_reports_what_the_producers_listed();
    super::facts_tests::a_station_with_nothing_standing_out_has_no_facts_to_report();
    super::facts_tests::each_secret_fact_is_a_list_of_names();
    super::facts_tests::each_assistant_fact_is_one_the_old_list_told();
    super::facts_tests::an_assistant_session_on_an_acp_agent_without_a_tool_limit_is_outside_the_default_profile();
    super::facts_tests::each_operation_fact_names_the_operations();
    super::facts_tests::each_plugin_fact_names_the_libraries();
    super::facts_tests::remaining_operation_agent_pool_unex_sealing_and_gateway_facts();
    super::facts_tests::moment_facts_refuse_by_default_and_name_policy_layer_and_rule();
    super::facts_tests::a_runner_of_another_build_and_an_ambient_login_are_reported_and_a_profile_may_refuse();
    super::facts_tests::an_unknown_clearance_is_refused_by_the_default_profile();
    super::facts_tests::a_grant_that_reaches_beyond_reading_is_judged_by_the_profile_in_force();
    super::facts_tests::a_repair_of_a_stations_host_runs_waits_or_is_refused_as_the_profile_says();
    super::facts_tests::a_station_charge_act_on_its_host_runs_waits_or_is_refused_as_the_profile_says();
    super::facts_tests::what_the_station_verifies_by_itself_is_what_the_profile_lets_it();
    a_keeper_not_posted_to_its_operation_alone_is_reported_and_one_that_is_is_not();
    let tripped = super::TRIPPED.with(|set| set.borrow().clone());
    let shipped = Install::shipped().unwrap().policy(DEFAULT_POLICY).unwrap();
    for (section, key) in NOTHING_LOOSER {
        let rule = &shipped.rules[section][key];
        assert_eq!(
            (rule.expect, rule.value.as_deref()),
            (RuleKind::AtLeast, Some("none")),
            "{section} {key} is not a rule nothing can trip"
        );
        assert!(
            !tripped.contains_key(&(section.to_owned(), key.to_owned())),
            "{section} {key} was tripped: it is not a rule nothing can trip"
        );
    }
    let mut untripped = Vec::new();
    let mut compared = 0;
    for (section, keys) in &shipped.rules {
        for key in keys.keys() {
            let path: KeyPath = key.parse().unwrap();
            if NOTHING_LOOSER.contains(&(section.as_str(), key.as_str())) {
                continue;
            }
            let Some(finding) = tripped.get(&(section.clone(), path.to_string())) else {
                untripped.push(format!("{section} {key}"));
                continue;
            };
            let line = finding.line();
            println!("{line}");
            assert!(
                !line.contains("or what ranks"),
                "which way it ranks is not known: {line}"
            );
            // The value is outside what the sentence says, by its size: a number, a time with its unit, or no
            // bound at all, which is past every one.
            let size = |text: &str| {
                if text == "none" {
                    return Some(f64::INFINITY);
                }
                let digits = text.trim_end_matches(|letter: char| letter.is_ascii_alphabetic());
                let unit = match &text[digits.len()..] {
                    "h" => 3_600.0,
                    "m" => 60.0,
                    "ns" => 1e-9,
                    "" | "s" => 1.0,
                    _ => return None,
                };
                digits.parse::<f64>().ok().map(|number| number * unit)
            };
            let found = finding
                .value
                .split_once('(')
                .and_then(|(_, value)| size(value.trim_end_matches(')')));
            let bound = finding.rule.value.as_deref().and_then(size);
            if let (Some(found), Some(bound)) = (found, bound)
                && finding.rule.expect.starts_with("at_")
            {
                compared += 1;
                let holds = if line.contains(" at most ") || line.contains(" a limit of ") {
                    found <= bound
                } else {
                    found >= bound
                };
                assert!(!holds, "the value is what the sentence expects: {line}");
            }
        }
    }
    assert!(
        untripped.is_empty(),
        "{} rules of default.toml that no fixture trips: {untripped:#?}",
        untripped.len()
    );
    assert!(
        compared > 300,
        "{compared} sentences compared with their value"
    );
}

#[test]
fn conversations_private_false_is_reported_outside_the_default_profile() {
    use crate::directorates::m::assistant::AssistantSettings;
    let default = layers(PoliciesRecord::default()).effective().unwrap();
    let open = layers(using("open")).effective().unwrap();
    let key = ConfigRecord::SINGLETON_KEY;
    let kept = AssistantSettings::default().to_value().unwrap();
    assert!(AssistantSettings::default().conversations_private());
    assert_eq!(
        producers::found(&default, ConfigRecord::Assistant, key, &kept),
        Vec::<String>::new(),
        "private conversations are what the default profile accepts"
    );
    let off = AssistantSettings::builder()
        .conversations_private(false)
        .build()
        .to_value()
        .unwrap();
    assert_eq!(
        producers::found(&default, ConfigRecord::Assistant, key, &off),
        ["conversations_private"]
    );
    // A person who chose the open profile is not told.
    assert!(
        open.judge_record(ConfigRecord::Assistant, key, None, &off)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_quarantine_that_lifts_itself_is_accepted_by_default_and_open_and_reported_by_attended() {
    use crate::directorates::medical::quarantine::QuarantinePolicy;
    let lifting = views::OperationKeys::default();
    let manual = views::OperationKeys {
        quarantine: views::QuarantineKeys::of(&QuarantinePolicy {
            lift_after_secs: 0,
            ..QuarantinePolicy::default()
        }),
        ..Default::default()
    };
    for (profile, lifting_accepted, manual_accepted) in [
        ("default", true, true),
        ("open", true, true),
        ("attended", false, true),
    ] {
        let effective = layers(using(profile)).effective().unwrap();
        assert_eq!(
            effective.accepts_operation(&lifting, "quarantine.lifts_itself"),
            lifting_accepted,
            "{profile}: lifts itself"
        );
        assert_eq!(
            effective.accepts_operation(&manual, "quarantine.lifts_itself"),
            manual_accepted,
            "{profile}: manual release"
        );
    }
    let attended = layers(using("attended")).effective().unwrap();
    let found = attended.judge_operation(&lifting).unwrap();
    assert!(
        found.found.iter().any(|finding| finding.key == "quarantine.lifts_itself"
            && finding.policy == "attended"),
        "{found:?}"
    );
}
