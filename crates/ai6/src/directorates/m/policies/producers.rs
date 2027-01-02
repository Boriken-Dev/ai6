//! Golden expectations of findings against the shipped policies: every expected `(section, key)`
//! is a finding of `default`, and `open` reports nothing.
//!
//! A family is driven through every key its description ranks: the key is moved one step past its
//! default (and, where a bound can be lifted, lifted), and the `(section, key)` of the policy
//! findings must match the expected set one to one.

use std::time::Duration;

use coqui_builder::describe::Rank;
use coqui_builder::{Describe, Description, Leaf};
use guatiao::{Map, ToValue, TryAsRef, Value};

use super::*;
use crate::bounds::{Limit, Rate, Seconds, TimeLimit};

/// A ranked key of a description: where it is, the text of its default and the way it ranks.
#[derive(Debug, Clone)]
pub(super) struct Ranked {
    pub path: String,
    pub ty: &'static str,
    pub default: Option<String>,
    pub rank: Rank,
    pub title: String,
}

/// Every key of `description` that declares a rank, with its default.
pub(super) fn ranked(description: &Description) -> Vec<Ranked> {
    fn walk(root: &Description, prefix: &[String], at: &Description, out: &mut Vec<Ranked>) {
        let Some(fields) = at.group_fields() else {
            return;
        };
        for field in fields {
            let mut path = prefix.to_vec();
            path.push(field.key.clone());
            if let Some(rank) = field.description.notes().rank
                && let coqui_builder::describe::Kind::Leaf(info) = field.description.kind()
            {
                let segments: Vec<coqui_builder::path::Segment> = path
                    .iter()
                    .map(|key| coqui_builder::path::Segment::key(key.as_str()))
                    .collect();
                out.push(Ranked {
                    path: path.join("."),
                    ty: info.ty(),
                    default: root.default_at(&segments),
                    rank,
                    title: field
                        .description
                        .notes()
                        .title
                        .clone()
                        .unwrap_or_else(|| field.key.clone()),
                });
            } else {
                walk(root, &path, &field.description, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(description, &[], description, &mut out);
    out
}

/// `value` with the key at `path` set to `new`; a table the value lacks is made.
pub(super) fn with(value: &Value, path: &[&str], new: &Value) -> Value {
    let mut copy = TryAsRef::<Map>::try_as_ref(value)
        .cloned()
        .unwrap_or_else(Map::new);
    match path {
        [last] => copy.set(last, new.clone()),
        [first, rest @ ..] => {
            let inner = copy
                .get(first)
                .cloned()
                .unwrap_or_else(|| Map::new().into());
            copy.set(first, with(&inner, rest, new));
        }
        [] => {}
    }
    copy.into()
}

/// The values a ranked key takes that rank below its default: one step past it, and the bound
/// lifted where the type can lift it. An ascending key ranks lower the smaller it is.
pub(super) fn below_default(item: &Ranked) -> Vec<Value> {
    let Some(default) = item.default.as_deref() else {
        return Vec::new();
    };
    let down = item.rank == Rank::Ascending;
    let mut values = Vec::new();
    match item.ty {
        "Limit" => {
            let Some(n) = Limit::from_text(default).unwrap().get() else {
                return Vec::new();
            };
            values.push(Limit::at(n + 1).to_value().unwrap());
            values.push(Limit::UNBOUNDED.to_value().unwrap());
        }
        "TimeLimit" => {
            let Some(n) = TimeLimit::from_text(default).unwrap().get() else {
                return Vec::new();
            };
            values.push(
                TimeLimit::at(n + Duration::from_secs(1))
                    .to_value()
                    .unwrap(),
            );
            values.push(TimeLimit::UNBOUNDED.to_value().unwrap());
        }
        "Rate" => {
            let Some(n) = Rate::from_text(default).unwrap().get() else {
                return Vec::new();
            };
            values.push(Rate::at(n + 1.0).to_value().unwrap());
            values.push(Rate::UNBOUNDED.to_value().unwrap());
        }
        "Seconds" => {
            let n = Seconds::from_text(default).unwrap().0;
            let step = Duration::from_secs(1);
            values.push(
                Seconds(if down { n - step } else { n + step })
                    .to_value()
                    .unwrap(),
            );
        }
        "u32" => {
            let n: u32 = default.parse().unwrap();
            values.push(if down { n - 1 } else { n + 1 }.to_value().unwrap());
        }
        "u64" => {
            let n: u64 = default.parse().unwrap();
            values.push(if down { n - 1 } else { n + 1 }.to_value().unwrap());
        }
        "usize" => {
            let n: usize = default.parse().unwrap();
            values.push(if down { n - 1 } else { n + 1 }.to_value().unwrap());
        }
        "f64" => {
            let n: f64 = default.parse().unwrap();
            values.push(if down { n - 1.0 } else { n + 1.0 }.to_value().unwrap());
        }
        other => panic!("{} ranks a {other}", item.path),
    }
    values
}

/// What `default` reports of the stored record `value` of `family` at `key`, as sorted keys.
pub(super) fn found(
    policy: &EffectivePolicy,
    family: ConfigRecord,
    key: &str,
    value: &Value,
) -> Vec<String> {
    let findings = policy.judge_record(family, key, None, value).unwrap();
    let mut places: Vec<String> = findings
        .found
        .iter()
        .map(|finding| {
            let label = if family.is_singleton() {
                family.name().to_owned()
            } else {
                format!("{}:{key}", family.name())
            };
            assert_eq!(finding.section, label);
            assert_eq!(finding.policy, "default");
            assert_eq!(finding.response, OnUnmet::Report, "{}", finding.key);
            assert!(finding.note.is_some(), "{} has its note", finding.key);
            finding.key.clone()
        })
        .collect();
    places.sort();
    places
}

/// The two shipped policies a table is held to: `default` reports what the producers listed and
/// `open` reports nothing.
pub(super) struct Judges<'a> {
    pub default: &'a EffectivePolicy,
    pub open: &'a EffectivePolicy,
}

/// One family of the golden table: the stored record at its defaults, and the keys its rules
/// cover. `V` is the type its section is described by.
pub(super) struct Family<V> {
    pub record: ConfigRecord,
    pub key: &'static str,
    pub base: fn() -> Value,
    /// Keys the type ranks that are intentionally not rule-reported.
    pub unlisted: &'static [&'static str],
    pub view: std::marker::PhantomData<V>,
}

impl<V: Describe> Family<V> {
    /// What `default` finds for `moved` (while `open` reports nothing), as sorted keys.
    pub fn judge_default(&self, policy: &Judges, moved: &Value) -> Vec<String> {
        let open = policy
            .open
            .judge_record(self.record, self.key, None, moved)
            .unwrap();
        assert!(open.is_empty(), "open reports nothing: {:?}", open.found);
        found(policy.default, self.record, self.key, moved)
    }

    /// Moves every ranked key past its default, one at a time, and holds `default`'s findings
    /// to that key alone; the defaults give none.
    pub fn sweep(&self, policy: &Judges) {
        let defaults = (self.base)();
        let new = self.judge_default(policy, &defaults);
        assert_eq!(
            new,
            Vec::<String>::new(),
            "{}: defaults give none",
            self.record
        );
        let mut checked = 0;
        for item in ranked(&V::description()) {
            if self.unlisted.contains(&item.path.as_str()) {
                continue;
            }
            let path: Vec<&str> = item.path.split('.').collect();
            for new in below_default(&item) {
                let moved = with(&defaults, &path, &new);
                let found = self.judge_default(policy, &moved);
                assert_eq!(
                    found,
                    vec![item.path.clone()],
                    "{}.{} moved",
                    self.record,
                    item.path
                );
                checked += 1;
            }
        }
        assert!(checked > 0, "{} has ranked keys", self.record);
    }

    /// A case that sets `path` to `new` and checks the golden `keys`.
    pub fn case(&self, policy: &Judges, path: &[&str], new: &Value, keys: &[&str]) {
        let moved = with(&(self.base)(), path, new);
        let found = self.judge_default(policy, &moved);
        let mut keys: Vec<String> = keys.iter().map(|key| (*key).to_owned()).collect();
        keys.sort();
        assert_eq!(found, keys, "{} {path:?}", self.record);
    }
}

/// The rules of a family's ranked keys as `default.toml` writes them, one line each.
#[cfg(test)]
fn rule_lines<T: Describe>(prefix: &str, keep: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut lines = Vec::new();
    for mut item in ranked(&T::description()) {
        if !keep(&item.path) {
            continue;
        }
        item.path = format!("{prefix}{}", item.path);
        let Some(default) = &item.default else {
            continue;
        };
        let title = item.title.replace('"', "'");
        // A key's rank rises as its setting accepts less, so the rule is `at_least` the default.
        let note = if item.rank == Rank::Ascending {
            format!("{title}: a value below {default} accepts less than the default does")
        } else {
            format!(
                "{title}: a value above {default}, or no bound, lets more through than the default does"
            )
        };
        lines.push(format!(
            "\"{}\" = {{ expect = \"at_least\", value = \"{default}\", note = \"{note}\" }}",
            item.path
        ));
    }
    lines
}

#[test]
#[ignore = "prints the rules of default.toml for the described families"]
fn print_the_rules() {
    use crate::directorates::m::config::{RegistryRecord, UnexRecord};
    use crate::directorates::m::roster::RosterSettings;
    let sections: Vec<(&str, Vec<String>)> = vec![
        ("unex", rule_lines::<UnexRecord>("", &|_| true)),
        ("registry", rule_lines::<RegistryRecord>("", &|_| true)),
        (
            "roster",
            rule_lines::<RosterSettings>("", &|key| key != "usage.keep" && key != "usage.every"),
        ),
        (
            "assistant",
            rule_lines::<super::views::AssistantKeys>("", &|_| true),
        ),
        (
            "operation",
            rule_lines::<super::views::OperationKeys>("", &|_| true),
        ),
        (
            "compartment",
            rule_lines::<super::views::CompartmentKeys>("", &|_| true),
        ),
        (
            "station",
            rule_lines::<crate::station::limits::OverlayLimits>("overlays.", &|key| {
                [
                    "manifest_bytes",
                    "manifest_depth",
                    "files",
                    "bytes",
                    "file_bytes",
                    "context_bytes",
                    "output_bytes",
                ]
                .contains(&key)
            }),
        ),
    ];
    for (section, lines) in sections {
        println!("\n[rules.{section}]");
        for line in lines {
            println!("{line}");
        }
    }
}

fn text(text: &str) -> Value {
    text.to_value().unwrap()
}

/// Every family of the table, moved key by key past its defaults.
#[allow(clippy::too_many_lines)]
pub(super) fn sweep_all(policy: &Judges) {
    use std::marker::PhantomData;

    use crate::directorates::m::assistant::AssistantSettings;
    use crate::directorates::m::compartments::Compartment;
    use crate::directorates::m::config::{RegistryRecord, UnexRecord};
    use crate::directorates::m::roster::RosterSettings;

    Family::<UnexRecord> {
        record: ConfigRecord::Unex,
        key: ConfigRecord::SINGLETON_KEY,
        base: || UnexRecord::default().to_value().unwrap(),
        // Liaison's waits and pages are chosen by the deployment; the default profile has no
        // rule for them.
        unlisted: &[
            "liaison.dial_wait",
            "liaison.proof_wait",
            "liaison.page",
            "liaison.max_page",
            // How many definitions the store keeps bounds nothing a person sends.
            "text.roster_history",
        ],
        view: PhantomData,
    }
    .sweep(policy);
    Family::<RegistryRecord> {
        record: ConfigRecord::Registry,
        key: ConfigRecord::SINGLETON_KEY,
        base: || RegistryRecord::default().to_value().unwrap(),
        // It paces a write and bounds nothing a person sends.
        unlisted: &["provider.replace_retry"],
        view: PhantomData,
    }
    .sweep(policy);
    Family::<RosterSettings> {
        record: ConfigRecord::Roster,
        key: ConfigRecord::SINGLETON_KEY,
        base: || RosterSettings::default().to_value().unwrap(),
        unlisted: &["usage.every", "usage.keep"],
        view: PhantomData,
    }
    .sweep(policy);
    Family::<super::views::AssistantKeys> {
        record: ConfigRecord::Assistant,
        key: ConfigRecord::SINGLETON_KEY,
        base: || AssistantSettings::default().to_value().unwrap(),
        // The default profile has no rule for these own-agent bounds.
        unlisted: &[
            "own_agent.idle_misses",
            "own_agent.stream_queue",
            "own_agent.send_wait",
            "own_agent.tool_cards_per_turn",
            "own_agent.commands",
        ],
        view: PhantomData,
    }
    .sweep(policy);
    Family::<super::views::CompartmentKeys> {
        record: ConfigRecord::Compartment,
        key: "c1",
        base: || {
            let mut compartment = Compartment::new("c1");
            compartment
                .actions
                .insert(crate::directorates::m::compartments::CompartmentAction::MissionStatus);
            compartment.to_definition().value().clone()
        },
        unlisted: &[],
        view: PhantomData,
    }
    .sweep(policy);
    operation().sweep(policy);
}

/// The `tls` rules: every key of the policy at its default.
#[cfg(feature = "station-tls")]
fn tls_rule_lines() -> Vec<String> {
    use coqui_builder::describe::Kind;
    fn walk(prefix: &[String], at: &Description, root: &Description, out: &mut Vec<String>) {
        let Some(fields) = at.group_fields() else {
            return;
        };
        for field in fields {
            let mut path = prefix.to_vec();
            path.push(field.key.clone());
            let name = path.join(".");
            let segments: Vec<coqui_builder::path::Segment> = path
                .iter()
                .map(|key| coqui_builder::path::Segment::key(key.as_str()))
                .collect();
            match field.description.kind() {
                Kind::Group(_) => walk(&path, &field.description, root, out),
                Kind::List(_) => {
                    let items = field.default_items.clone().or_else(|| {
                        root.resolve(&segments)
                            .and_then(|found| found.default_items().map(<[String]>::to_vec))
                    });
                    match items {
                        Some(items) => out.push(format!(
                            "\"{name}\" = {{ expect = \"items_equal\", values = [{}], note = \"the TLS policy's {name} is not the default's\" }}",
                            items
                                .iter()
                                .map(|item| format!("\"{item}\""))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )),
                        None => out.push(format!(
                            "\"{name}\" = {{ expect = \"absent\", note = \"the TLS policy sets {name}, which the default leaves out\" }}"
                        )),
                    }
                }
                Kind::Leaf(_) => {
                    if let Some(default) = root.default_at(&segments) {
                        out.push(format!(
                            "\"{name}\" = {{ expect = \"equal\", value = \"{default}\", note = \"the TLS policy's {name} is not the default's\" }}"
                        ));
                    } else {
                        out.push(format!(
                            "\"{name}\" = {{ expect = \"absent\", note = \"the TLS policy sets {name}, which the default leaves out\" }}"
                        ));
                    }
                }
                _ => out.push(format!("# {name}: not judged")),
            }
        }
    }
    let description = coqui_peer_tls::Policy::description();
    let mut out = Vec::new();
    walk(&[], &description, &description, &mut out);
    out
}

#[test]
#[ignore = "prints the tls rules of default.toml"]
fn print_the_tls_rules() {
    #[cfg(feature = "station-tls")]
    {
        println!("\n[rules.tls]");
        for line in tls_rule_lines() {
            println!("{line}");
        }
    }
}

fn flag(on: bool) -> Value {
    on.to_value().unwrap()
}

/// The cases a rank cannot sweep: a flag, a word, a bound that is only lifted, and the
/// `tls` policy.
#[allow(clippy::too_many_lines)]
pub(super) fn explicit_cases(policy: &Judges) {
    use std::marker::PhantomData;

    use crate::directorates::m::assistant::AssistantSettings;
    use crate::directorates::m::config::{RegistryRecord, UnexRecord};
    use crate::directorates::m::review::ReviewPolicy;

    let settings = ConfigRecord::SINGLETON_KEY;

    let cables = Family::<super::views::CableKeys> {
        record: ConfigRecord::Cables,
        key: settings,
        base: || Map::new().into(),
        unlisted: &[],
        view: PhantomData,
    };
    cables.case(
        policy,
        &["cross_operation"],
        &text("station_grants"),
        &["cross_operation"],
    );
    cables.case(policy, &["cross_operation"], &text("compartments"), &[]);

    let assistant = Family::<super::views::AssistantKeys> {
        record: ConfigRecord::Assistant,
        key: settings,
        base: || AssistantSettings::default().to_value().unwrap(),
        unlisted: &[],
        view: PhantomData,
    };
    for key in [
        "allow_elevated",
        "unsandboxed_scripts",
        "skills_allow_tools",
    ] {
        assistant.case(policy, &[key], &flag(true), &[key]);
        assistant.case(policy, &[key], &flag(false), &[]);
    }
    assistant.case(
        policy,
        &["conversations_private"],
        &flag(false),
        &["conversations_private"],
    );
    assistant.case(policy, &["conversations_private"], &flag(true), &[]);
    assistant.case(
        policy,
        &["pages", "network"],
        &text("open"),
        &["pages.network"],
    );
    assistant.case(policy, &["pages", "network"], &text("own"), &[]);
    assistant.case(policy, &["pages", "network"], &text("none"), &[]);

    let unex = Family::<UnexRecord> {
        record: ConfigRecord::Unex,
        key: settings,
        base: || UnexRecord::default().to_value().unwrap(),
        unlisted: &[],
        view: PhantomData,
    };
    unex.case(
        policy,
        &["key_ttl"],
        &0.0f64.to_value().unwrap(),
        &["key_ttl"],
    );
    unex.case(policy, &["key_ttl"], &5.0f64.to_value().unwrap(), &[]);
    let plain = ["negotiate", "plain"];
    unex.case(policy, &plain, &flag(true), &["negotiate.plain"]);
    unex.case(policy, &plain, &flag(false), &[]);

    let registry = Family::<RegistryRecord> {
        record: ConfigRecord::Registry,
        key: settings,
        base: || RegistryRecord::default().to_value().unwrap(),
        unlisted: &[],
        view: PhantomData,
    };
    let catch_up = ["limits", "sleepers", "catch_up"];
    registry.case(
        policy,
        &catch_up,
        &TimeLimit::UNBOUNDED.to_value().unwrap(),
        &["limits.sleepers.catch_up"],
    );
    registry.case(
        policy,
        &catch_up,
        &TimeLimit::secs(5).to_value().unwrap(),
        &[],
    );

    let review = Family::<super::views::ReviewKeys> {
        record: ConfigRecord::Review,
        key: "r1",
        base: || ReviewPolicy::new(Vec::new()).to_value().unwrap(),
        unlisted: &[],
        view: PhantomData,
    };
    review.case(
        policy,
        &["pass_at"],
        &0.5f64.to_value().unwrap(),
        &["pass_at"],
    );
    review.case(policy, &["pass_at"], &1.0f64.to_value().unwrap(), &[]);
    review.case(
        policy,
        &["reviewer_timeout_secs"],
        &0u64.to_value().unwrap(),
        &["reviewer_timeout_secs"],
    );
    review.case(
        policy,
        &["reviewer_timeout_secs"],
        &1u64.to_value().unwrap(),
        &[],
    );
}

#[cfg(feature = "station-tls")]
pub(super) fn tls_cases(policy: &Judges) {
    use coqui_peer_tls::Policy;

    fn value_of(policy: &Policy) -> Value {
        guatiao_builder::to_value(policy).unwrap()
    }
    fn lines(value: &Value) -> Vec<String> {
        let policy: Policy = guatiao_builder::from_value(value).unwrap();
        policy
            .non_defaults()
            .iter()
            .map(|difference| difference.setting.to_owned())
            .collect()
    }
    let tls = Family::<Policy> {
        record: ConfigRecord::Tls,
        key: ConfigRecord::SINGLETON_KEY,
        base: || value_of(&Policy::default()),
        unlisted: &[],
        view: std::marker::PhantomData,
    };
    assert!(tls.judge_default(policy, &(tls.base)()).is_empty());
    let cases: Vec<(&str, Policy)> = vec![
        ("modern", Policy::modern()),
        ("legacy", Policy::legacy()),
        ("resumption", {
            let mut policy = Policy::default();
            policy.allow_resumption = true;
            policy
        }),
        ("validity", {
            let mut policy = Policy::default();
            policy.check_validity = false;
            policy
        }),
        ("chain", {
            let mut policy = Policy::default();
            policy.allow_chain_when_pinned = true;
            policy
        }),
        ("ems", {
            let mut policy = Policy::default();
            policy.require_ems = false;
            policy
        }),
        ("suites", {
            let mut policy = Policy::default();
            policy.cipher_suites = Some(vec!["TLS13_AES_256_GCM_SHA384".to_owned()]);
            policy
        }),
        ("groups", {
            let mut policy = Policy::default();
            policy.kx_groups = Some(vec!["X25519".to_owned()]);
            policy
        }),
        ("waiting", {
            let mut policy = Policy::default();
            policy.waiting.per_source += 1;
            policy.waiting.total += 1;
            policy.waiting.rerecord += Duration::from_secs(1);
            policy
        }),
        ("certificate", {
            let mut policy = Policy::default();
            policy.certificate = coqui_peer_tls::CertificateType::RawPublicKey;
            policy
        }),
        ("crypto", {
            let mut policy = Policy::default();
            policy.crypto = coqui_peer_tls::Crypto::AwsLc;
            policy
        }),
        ("profiles", {
            let mut policy = Policy::default();
            policy.cipher_profiles = Vec::new();
            policy
        }),
        ("everything", {
            let mut policy = Policy::legacy();
            policy.allow_resumption = true;
            policy.check_validity = false;
            policy.allow_chain_when_pinned = true;
            policy.cipher_suites = Some(vec!["TLS13_AES_256_GCM_SHA384".to_owned()]);
            policy
        }),
    ];
    for (what, moved) in cases {
        let mut expected = lines(&value_of(&moved));
        expected.sort();
        let found = tls.judge_default(policy, &value_of(&moved));
        assert!(!expected.is_empty(), "{what}: golden non-empty");
        assert_eq!(found, expected, "{what}: (new | golden)");
    }
}

/// The `operation` family: the `issues`, `green_ink`, `harness` and `vetting` settings of a stored Operation.
fn operation() -> Family<super::views::OperationKeys> {
    use crate::directorates::m::issues::IssuePolicy;
    Family {
        record: ConfigRecord::Operation,
        key: "G",
        base: || {
            let mut operation = Map::new();
            operation.set("issues", IssuePolicy::default().to_value().unwrap());
            operation.into()
        },
        unlisted: &[
            "vetting.max_brief_bytes",
            "vetting.max_per_hour",
            "vetting.max_per_source_per_hour",
            "vetting.max_proposal_reviews_per_hour",
            "vetting.max_proposal_reviews_per_run_per_hour",
        ],
        view: std::marker::PhantomData,
    }
}

/// The `issues` rules (over the `operation` record), plus `green_ink`, `harness` and `vetting`.
#[allow(clippy::too_many_lines)]
pub(super) fn operation_cases(policy: &Judges) {
    use crate::bootstrap::format::{Format, parse_as};

    let ops = operation();
    for (key, loose, strict) in [
        ("preset", "licensed", "strict"),
        ("on_secret", "redact", "refuse"),
        ("links", "any", "tracker"),
        ("create", "direct", "propose"),
    ] {
        let place = format!("issues.{key}");
        ops.case(policy, &["issues", key], &text(loose), &[&place]);
        ops.case(policy, &["issues", key], &text(strict), &[]);
    }
    // `off` writes nothing, so it was never listed.
    ops.case(policy, &["issues", "create"], &text("off"), &[]);

    // `green_ink`, `harness`, `vetting` on `[operation.G]`.
    let check_op = |toml: &str, expected: &[&str]| {
        let full = format!("[operation.G]\n{toml}");
        let doc = parse_as(Format::Toml, &full).expect("valid op toml");
        let map = TryAsRef::<Map>::try_as_ref(&doc).unwrap();
        let op_val = TryAsRef::<Map>::try_as_ref(map.get("operation").unwrap())
            .unwrap()
            .get("G")
            .unwrap();
        let mut new_keys: Vec<String> = policy
            .default
            .judge_record(ConfigRecord::Operation, "G", None, op_val)
            .unwrap()
            .found
            .into_iter()
            .map(|f| f.key)
            .collect();
        new_keys.sort();
        let mut expected_sorted: Vec<&str> = expected.to_vec();
        expected_sorted.sort();
        assert_eq!(new_keys, expected_sorted, "policy keys for:\n{toml}");
        assert!(
            policy
                .open
                .judge_record(ConfigRecord::Operation, "G", None, op_val)
                .unwrap()
                .is_empty()
        );
    };

    let sha1 = format!("sha1:{}", "11".repeat(20));
    let sha256 = format!("sha256:{}", "22".repeat(32));
    check_op("", &[]);
    check_op(
        "green_ink = { coalesce = \"step\", pause_lane = false, check_issue_links = false, requesters = [\"desk\", \"field\", \"00\"], unattended = { field = [\"push\"] }, protected = [\"refs/heads/main\"] }",
        &[
            "green_ink.coalesce",
            "green_ink.pause_lane",
            "green_ink.check_issue_links",
            "green_ink.requesters",
            "green_ink.unattended",
            "green_ink.protected_missing",
        ],
    );
    check_op(
        "green_ink = { preset = \"licensed\" }",
        &["green_ink.unattended"],
    );
    check_op(
        "green_ink = { charge_decides = [\"merge\", \"clearance\"] }",
        &["green_ink.charge_decides"],
    );
    // What an Operation chooses for a person, and for its charge to settle, is no report.
    check_op("green_ink = { person = [\"release\"] }", &[]);
    check_op(
        "vetting = { charge_settles_held = false, shipped_class_days = 0 }",
        &[],
    );
    check_op("quarantine = { lift_after_hours = 0 }", &[]);
    check_op(
        "harness = { project_settings = \"load\" }",
        &["harness.project_settings"],
    );
    check_op(
        &format!("harness = {{ project_settings = \"pinned\", pin = \"{sha1}\" }}"),
        &["harness.pin_digest"],
    );
    check_op(
        &format!("harness = {{ project_settings = \"pinned\", pin = \"{sha256}\" }}"),
        &[],
    );
    check_op("vetting = \"off\"", &["vetting.enabled"]);
    check_op(
        "vetting = { max_brief_bytes = 65537, max_per_hour = 21, max_per_source_per_hour = 11, duplicates = false, budget = false, screening = \"off\", html_comments = false, review = \"off\", max_proposal_reviews_per_hour = 21, max_proposal_reviews_per_run_per_hour = 6 }",
        &[
            "vetting.max_brief_bytes",
            "vetting.max_per_hour",
            "vetting.max_per_source_per_hour",
            "vetting.duplicates",
            "vetting.budget",
            "vetting.screening",
            "vetting.html_comments",
            "vetting.review",
            "vetting.max_proposal_reviews_per_hour",
            "vetting.max_proposal_reviews_per_run_per_hour",
        ],
    );
    check_op(
        "vetting = { max_per_hour = 0, max_per_source_per_hour = 0, max_proposal_reviews_per_hour = 0, max_proposal_reviews_per_run_per_hour = 0 }",
        &[
            "vetting.max_per_hour",
            "vetting.max_per_source_per_hour",
            "vetting.max_proposal_reviews_per_hour",
            "vetting.max_proposal_reviews_per_run_per_hour",
        ],
    );
    check_op(
        "vetting = { screening = \"all\", review = \"all\", max_brief_bytes = 1024 }",
        &[],
    );
}

/// All remaining sections from Part 2: `pool`, `theater`, `bootstrap`, `unex_bootstrap`,
/// `plugin_scan`, and `provider:agent/*`.
#[allow(clippy::too_many_lines)]
pub(super) fn remaining_cases(policy: &Judges) {
    use crate::bootstrap::format::{Format, parse_as};

    // `pool`: inline_credentials & assistant_network.
    let pool_family = Family::<super::views::PoolKeys> {
        record: ConfigRecord::Pool,
        key: "p",
        base: || {
            let mut acct = Map::new();
            acct.set("kind", "claude-oauth-token");
            let mut accounts = Map::new();
            accounts.set("a", acct);
            let mut m = Map::new();
            m.set("handler", "claude");
            m.set("account", accounts);
            m.into()
        },
        unlisted: &[],
        view: std::marker::PhantomData,
    };
    pool_family.case(
        policy,
        &["allow_inline_credentials"],
        &flag(true),
        &["allow_inline_credentials"],
    );
    pool_family.case(policy, &["allow_inline_credentials"], &flag(false), &[]);
    pool_family.case(
        policy,
        &["assistant_network"],
        &text("open"),
        &["assistant_network"],
    );
    pool_family.case(policy, &["assistant_network"], &text("denied"), &[]);
    {
        let mut lim = with(
            &(pool_family.base)(),
            &["assistant_network"],
            &text("limited"),
        );
        assert!(
            policy
                .default
                .judge_record(ConfigRecord::Pool, "p", None, &lim)
                .unwrap()
                .is_empty()
        );
        let hosts: Value = vec!["api.example.test".to_owned()].to_value().unwrap();
        lim = with(&lim, &["assistant_allowed_hosts"], &hosts);
        assert_eq!(
            policy
                .default
                .judge_record(ConfigRecord::Pool, "p", None, &lim)
                .unwrap()
                .places(),
            [("pool:p", "assistant_network")]
        );
    }

    // `theater`: ssh_trust_on_first_use, local_runner_command, local_runner_state_dir, cables.
    let check_theater = |id: &str, toml: &str, expected: &[&str]| {
        let doc = parse_as(Format::Toml, toml).expect("valid theater toml");
        let mut new_keys: Vec<String> = policy
            .default
            .judge_record(ConfigRecord::Theater, id, None, &doc)
            .unwrap()
            .found
            .into_iter()
            .map(|f| f.key)
            .collect();
        new_keys.sort();
        let mut exp: Vec<&str> = expected.to_vec();
        exp.sort();
        assert_eq!(new_keys, exp, "policy theater keys:\n{toml}");
        assert!(
            policy
                .open
                .judge_record(ConfigRecord::Theater, id, None, &doc)
                .unwrap()
                .is_empty()
        );
    };
    check_theater("local", "access = \"local\"", &[]);
    check_theater(
        "local",
        "access = \"local\"\nrunner = { command = \"/bin/r\", state_dir = \"/tmp/s\" }\ncables = \"optional\"",
        &["local_runner_command", "local_runner_state_dir", "cables"],
    );
    check_theater(
        "box",
        "access = { ssh = { host = \"b\", user = \"u\", trust_on_first_use = true } }\nrunner = { command = \"/bin/r\", state_dir = \"/tmp/s\" }",
        &["ssh_trust_on_first_use"],
    );
    check_theater(
        "box",
        &format!(
            "access = {{ ssh = {{ host = \"b\", user = \"u\", host_key = \"sha256:{}\", trust_on_first_use = true }} }}",
            "ab".repeat(32)
        ),
        &[],
    );

    // `bootstrap` and `unex_bootstrap` golden `(section, key)` expectations.
    let check_bootstrap =
        |cfg: &str, expected_station: &[(&str, &str)], expected_unex: &[(&str, &str)]| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("ai6.cfg");
            std::fs::write(&path, cfg).unwrap();
            let located = crate::bootstrap::Bootstrap::find_in(&crate::bootstrap::SearchPath::new(
                crate::bootstrap::FILE_NAME,
                crate::bootstrap::CONFIG_ENV,
                Some(&path),
            ))
            .unwrap();

            let found_station = policy
                .default
                .judge_bootstrap(&crate::directorates::m::policies::BootstrapKeys::of(
                    &located,
                ))
                .unwrap();
            assert_eq!(
                found_station.places(),
                expected_station,
                "bootstrap mismatch for:\n{cfg}"
            );
            assert!(
                policy
                    .open
                    .judge_bootstrap(&crate::directorates::m::policies::BootstrapKeys::of(
                        &located
                    ))
                    .unwrap()
                    .is_empty()
            );

            let found_unex = policy
                .default
                .judge_unex_bootstrap(&crate::directorates::m::policies::UnexBootstrapKeys::of(
                    &located,
                ))
                .unwrap();
            assert_eq!(
                found_unex.places(),
                expected_unex,
                "unex_bootstrap mismatch for:\n{cfg}"
            );
            assert!(
                policy
                    .open
                    .judge_unex_bootstrap(&crate::directorates::m::policies::UnexBootstrapKeys::of(
                        &located
                    ))
                    .unwrap()
                    .is_empty()
            );
        };
    check_bootstrap("", &[], &[]);
    check_bootstrap(
        "[provider]\npassword = { provider = \"env\", key = \"PROV_PW\" }\nlocation = \"postgres://u:secret@db.example.test/ai6?sslmode=disable\"\n\
         [registry]\npassword = { provider = \"inline\", value = \"pw\" }\nsqlite_busy_timeout = 60\nlocation = \"postgres://u@db2.example.test/ai6?sslmode=require\"\n\
         [unex]\nstation_token = { provider = \"env\", key = \"TOK\" }\nproxy_secret = { provider = \"env\", key = \"PS\" }\nfactor_key = { provider = \"env\", key = \"FK\" }\nca_file = \"ca.pem\"\nwebtransport = true\nfactor_key_min_bytes = 16\nproxy_secret_min_bytes = 16\n\
         [unex.liaison]\nplain_beyond_loopback = true\n",
        &[
            ("bootstrap", "provider.password"),
            ("bootstrap", "provider.sql_password_in_url"),
            ("bootstrap", "provider.sql_tls"),
            ("bootstrap", "registry.password"),
            ("bootstrap", "registry.sql_tls"),
            ("bootstrap", "registry.sqlite_busy_timeout"),
            ("bootstrap", "unex.ca_file"),
            ("bootstrap", "unex.station_token"),
        ],
        &[
            ("unex_bootstrap", "provider.password"),
            ("unex_bootstrap", "provider.sql_password_in_url"),
            ("unex_bootstrap", "provider.sql_tls"),
            ("unex_bootstrap", "registry.password"),
            ("unex_bootstrap", "registry.sql_tls"),
            ("unex_bootstrap", "registry.sqlite_busy_timeout"),
            ("unex_bootstrap", "unex.factor_key"),
            ("unex_bootstrap", "unex.factor_key_min_bytes"),
            ("unex_bootstrap", "unex.liaison.plain_beyond_loopback"),
            ("unex_bootstrap", "unex.proxy_secret"),
            ("unex_bootstrap", "unex.proxy_secret_min_bytes"),
            ("unex_bootstrap", "unex.station_token"),
            ("unex_bootstrap", "unex.webtransport"),
        ],
    );

    // `plugin_scan`: BundleLimits defaults + raised limits.
    {
        let scan_default = crate::directorates::m::policies::PluginScanKeys::default();
        assert!(
            policy
                .default
                .judge_plugin_scan(&scan_default)
                .unwrap()
                .is_empty()
        );
        let mut raised = scan_default;
        raised.profile_off = true;
        raised.unpinned_with_pin_set = true;
        raised.pin_mismatch = true;
        raised.md5_pin = true;
        raised.sha1_pin = true;
        raised.unpinned_without_pin_set = true;
        raised.publisher_signature_only = true;
        raised.reaches_other_providers = true;
        raised.unsandboxed_account_provider = true;
        raised.source_paths = true;
        raised.source_home = true;
        raised.source_other_setting = true;
        raised.shared_interpreter_reach_widened = true;
        raised.bundle_limits.manifest_bytes += 1;
        raised.bundle_limits.total_bytes += 1;
        raised.bundle_limits.files += 1;
        raised.bundle_limits.depth += 1;
        raised.bundle_limits.paths += 1;
        let found = policy.default.judge_plugin_scan(&raised).unwrap();
        assert_eq!(
            found.places(),
            [
                ("plugin_scan", "bundle_limits.depth"),
                ("plugin_scan", "bundle_limits.files"),
                ("plugin_scan", "bundle_limits.manifest_bytes"),
                ("plugin_scan", "bundle_limits.paths"),
                ("plugin_scan", "bundle_limits.total_bytes"),
                ("plugin_scan", "md5_pin"),
                ("plugin_scan", "pin_mismatch"),
                ("plugin_scan", "profile_off"),
                ("plugin_scan", "publisher_signature_only"),
                ("plugin_scan", "reaches_other_providers"),
                ("plugin_scan", "sha1_pin"),
                ("plugin_scan", "shared_interpreter_reach_widened"),
                ("plugin_scan", "source_home"),
                ("plugin_scan", "source_other_setting"),
                ("plugin_scan", "source_paths"),
                ("plugin_scan", "unpinned_with_pin_set"),
                ("plugin_scan", "unpinned_without_pin_set"),
                ("plugin_scan", "unsandboxed_account_provider"),
            ]
        );
        assert_eq!(found.refused().count(), 3);
        assert!(policy.open.judge_plugin_scan(&raised).unwrap().is_empty());
    }

    // The same keys as a scan sets them: the profile, the pins and the bundle limits are read
    // from the policy a scan runs under, and nothing here sets a key by hand.
    #[cfg(feature = "daemon")]
    {
        use crate::PluginProfile;
        use crate::station::plugins::{BundleLimits, PluginPolicy, check_libraries_under};
        #[derive(serde::Serialize)]
        struct Pin {
            pin: String,
        }
        let stored = |pin: String| {
            crate::directorates::m::config::StoredRecord::from_serde(&Pin { pin }).unwrap()
        };
        let pins = crate::directorates::m::config::pin_set([(
            "sha1.so".to_owned(),
            stored(format!("sha1:{}", "a".repeat(40))),
        )])
        .unwrap();
        let mut limits = BundleLimits::default();
        limits.manifest_bytes += 1;
        limits.paths += 1;
        let directory = tempfile::tempdir().unwrap();
        let scanned = check_libraries_under(
            &[directory.path().to_path_buf()],
            &PluginPolicy::builder(Some(pins))
                .profile(PluginProfile::Off)
                .bundle_limits(limits)
                .build(),
        );
        let found = policy
            .default
            .judge_plugin_scan(&scanned.policy_keys)
            .unwrap();
        assert_eq!(
            found.places(),
            [
                ("plugin_scan", "bundle_limits.manifest_bytes"),
                ("plugin_scan", "bundle_limits.paths"),
                ("plugin_scan", "profile_off"),
                ("plugin_scan", "sha1_pin"),
            ]
        );
        let reported = PluginPolicy::builder(None)
            .profile(PluginProfile::Strict)
            .build();
        assert!(
            policy
                .default
                .judge_plugin_scan(
                    &check_libraries_under(&[directory.path().to_path_buf()], &reported)
                        .policy_keys
                )
                .unwrap()
                .is_empty()
        );
    }

    // `provider:agent/*`.
    let acp_val = parse_as(
        Format::Toml,
        "unconfined_desk = true\nclient_tools = true\n",
    )
    .unwrap();
    assert_eq!(
        policy
            .default
            .judge_handler_settings("acp", &acp_val)
            .unwrap()
            .places(),
        [
            ("provider:agent/acp", "client_tools"),
            ("provider:agent/acp", "unconfined_desk"),
        ]
    );
    let agy_val = parse_as(
        Format::Toml,
        "allowed_tools = [\"read_file\", \"command(git)\", \"search_web\"]\ndenied_tools = [\"search_web\"]\n",
    )
    .unwrap();
    assert_eq!(
        policy
            .default
            .judge_handler_settings("antigravity", &agy_val)
            .unwrap()
            .places(),
        [("provider:agent/antigravity", "allowed_tools")]
    );
    let claude_safe = parse_as(
        Format::Toml,
        "allowed_tools = [\"Edit(/**)\", \"WebSearch\"]\ndenied_tools = [\"WebSearch\"]\n",
    )
    .unwrap();
    assert!(
        policy
            .default
            .judge_handler_settings("claude", &claude_safe)
            .unwrap()
            .is_empty()
    );
    // A bare Read, Glob or Grep lifts the working-directory rooting of a desk Run's reads.
    for tool in ["Read", "Glob", "Grep"] {
        let bare = parse_as(Format::Toml, &format!("allowed_tools = [\"{tool}\"]\n")).unwrap();
        assert_eq!(
            policy
                .default
                .judge_handler_settings("claude", &bare)
                .unwrap()
                .places(),
            [("provider:agent/claude", "allowed_tools")],
            "{tool}"
        );
    }
    let claude_loose = parse_as(
        Format::Toml,
        "allowed_tools = [\"Bash(git:*)\"]\nhook_plugin = true\n",
    )
    .unwrap();
    assert_eq!(
        policy
            .default
            .judge_handler_settings("claude", &claude_loose)
            .unwrap()
            .places(),
        [
            ("provider:agent/claude", "allowed_tools"),
            ("provider:agent/claude", "hook_plugin"),
        ]
    );
    // Codex has no handler setting a policy judges; what it reads is the tool check an Agent's
    // environment names, which `warn` turns from holding the thread back to starting it.
    let codex_val = parse_as(Format::Toml, "tool_check = \"warn\"\n").unwrap();
    let codex_found = policy
        .default
        .judge_handler_settings("codex", &codex_val)
        .unwrap();
    assert_eq!(
        codex_found.places(),
        [("provider:agent/codex", "tool_check")]
    );
    assert_eq!(codex_found.refused().count(), 0);
    // `escalation_under_sandbox` at `allow` lets an approved request leave a loadout's sandbox.
    let allow = parse_as(
        Format::Toml,
        "escalation_under_sandbox = \"allow\"
",
    )
    .unwrap();
    let allow_found = policy
        .default
        .judge_handler_settings("codex", &allow)
        .unwrap();
    assert_eq!(
        allow_found.places(),
        [("provider:agent/codex", "escalation_under_sandbox")]
    );
    assert_eq!(allow_found.refused().count(), 0);
    // `limit_kinds` other than the default four is outside the profile.
    let narrowed = parse_as(Format::Toml, "limit_kinds = [\"rate_limit\"]\n").unwrap();
    let narrowed_found = policy
        .default
        .judge_handler_settings("codex", &narrowed)
        .unwrap();
    assert_eq!(
        narrowed_found.places(),
        [("provider:agent/codex", "limit_kinds")]
    );
    let the_default = parse_as(
        Format::Toml,
        "limit_kinds = [\"usage_quota\", \"rate_limit\", \"credit\", \"context_window\"]\n",
    )
    .unwrap();
    assert_eq!(
        policy
            .default
            .judge_handler_settings("codex", &the_default)
            .unwrap()
            .places()
            .len(),
        0
    );

    // The keys of a bootstrap file a database password and a listener each set.
    {
        use crate::bootstrap::Bootstrap;
        let mut station = super::BootstrapKeys::from_bootstrap(&Bootstrap::default());
        station.registry.sql_password_in_url = true;
        let found = policy.default.judge_bootstrap(&station).unwrap();
        assert_eq!(
            found.places(),
            [("bootstrap", "registry.sql_password_in_url")]
        );
        assert!(policy.open.judge_bootstrap(&station).unwrap().is_empty());
        let mut gateway = super::UnexBootstrapKeys::from_bootstrap(&Bootstrap::default());
        gateway.registry.sql_password_in_url = true;
        gateway.unex.listen_beyond_loopback_without_tls = true;
        gateway.unex.pages_listen_beyond_loopback = true;
        let found = policy.default.judge_unex_bootstrap(&gateway).unwrap();
        assert_eq!(
            found.places(),
            [
                ("unex_bootstrap", "registry.sql_password_in_url"),
                ("unex_bootstrap", "unex.listen_beyond_loopback_without_tls"),
                ("unex_bootstrap", "unex.pages_listen_beyond_loopback"),
            ]
        );
        assert_eq!(found.refused().count(), 2);
        assert!(
            policy
                .open
                .judge_unex_bootstrap(&gateway)
                .unwrap()
                .is_empty()
        );
    }

    // The facts of sealing trust and of publishers, each a flag or a list.
    {
        let mut facts = super::StationFacts::default();
        facts.plugins.publisher_signature_alone = vec!["ed25519:00".to_owned()];
        facts.sealing.ignore_revocations = true;
        facts.sealing.m_signer_in_registry = true;
        facts.sealing.pins_no_root = true;
        facts.sealing.station_not_certified = true;
        let found = policy.default.judge_facts(&facts).unwrap();
        assert_eq!(
            found.places(),
            [
                ("facts", "plugins.publisher_signature_alone"),
                ("facts", "sealing.ignore_revocations"),
                ("facts", "sealing.m_signer_in_registry"),
                ("facts", "sealing.pins_no_root"),
                ("facts", "sealing.station_not_certified"),
            ]
        );
        assert!(policy.open.judge_facts(&facts).unwrap().is_empty());
    }
}
