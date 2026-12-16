//! The old lists of loosened settings against the shipped policies: every line a producer
//! printed is a finding of `default`, and `open` reports nothing.
//!
//! A family is driven through every key its description ranks: the key is moved one step past its
//! default (and, where a bound can be lifted, lifted), the old producer is asked what it listed,
//! and the `(section, key)` of its lines must be the findings of `default` one to one.

use std::collections::BTreeSet;
use std::time::Duration;

use coqui_builder::describe::Rank;
use coqui_builder::{Describe, Description, Inspect, Leaf};
use guatiao::{FromValue, Map, ToValue, TryAsRef, Value};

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
        [last] => copy.set(*last, new.clone()),
        [first, rest @ ..] => {
            let inner = copy
                .get(first)
                .cloned()
                .unwrap_or_else(|| Map::new().into());
            copy.set(*first, with(&inner, rest, new));
        }
        [] => {}
    }
    copy.into()
}

/// The values a ranked key takes that are looser than its default: one step past it, and the bound
/// lifted where the type can lift it. An ascending key is looser the smaller it is.
pub(super) fn looser(item: &Ranked) -> Vec<Value> {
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
            values.push(Seconds(n + Duration::from_secs(1)).to_value().unwrap());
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

/// The key an old line names: its first word, less the family's name and a dot.
pub(super) fn strip(prefix: &str, line: &str) -> String {
    let first = line.split_whitespace().next().unwrap_or_default();
    first
        .strip_prefix(&format!("{prefix}."))
        .unwrap_or(first)
        .to_owned()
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

/// One family of the table: the stored record at its defaults, the old producer's lines for a
/// stored record, and the key each line names. `V` is the type its section is described by.
pub(super) struct Family<V> {
    pub record: ConfigRecord,
    pub key: &'static str,
    pub base: fn() -> Value,
    pub old: fn(&Value) -> Vec<String>,
    pub old_key: fn(&str) -> String,
    /// Keys the type ranks that the producer never listed.
    pub unlisted: &'static [&'static str],
    pub view: std::marker::PhantomData<V>,
}

impl<V: Describe> Family<V> {
    /// What the old producer listed of `moved` and what `default` finds there, as keys.
    pub fn both(&self, policy: &Judges, moved: &Value) -> (Vec<String>, Vec<String>) {
        let mut old: Vec<String> = (self.old)(moved)
            .iter()
            .map(|line| (self.old_key)(line))
            .collect();
        old.sort();
        let open = policy
            .open
            .judge_record(self.record, self.key, None, moved)
            .unwrap();
        assert!(open.is_empty(), "open reports nothing: {:?}", open.found);
        (found(policy.default, self.record, self.key, moved), old)
    }

    /// Moves every ranked key past its default, one at a time, and holds `default`'s findings
    /// to the producer's lines; the defaults give none.
    pub fn sweep(&self, policy: &Judges) {
        let defaults = (self.base)();
        let (new, old) = self.both(policy, &defaults);
        assert_eq!(
            (new, old),
            (vec![], vec![]),
            "{}: defaults give none",
            self.record
        );
        let mut checked = 0;
        for item in ranked(&V::description()) {
            if self.unlisted.contains(&item.path.as_str()) {
                continue;
            }
            let path: Vec<&str> = item.path.split('.').collect();
            for new in looser(&item) {
                let moved = with(&defaults, &path, &new);
                let (found, old) = self.both(policy, &moved);
                assert_eq!(
                    found, old,
                    "{}.{} moved: (new | old)",
                    self.record, item.path
                );
                assert_eq!(
                    old,
                    vec![item.path.clone()],
                    "{} is listed alone",
                    item.path
                );
                checked += 1;
            }
        }
        assert!(checked > 0, "{} has ranked keys", self.record);
    }

    /// A case that sets `path` to `new` and names the keys the producer listed for it.
    pub fn case(&self, policy: &Judges, path: &[&str], new: &Value, keys: &[&str]) {
        let moved = with(&(self.base)(), path, new);
        let (found, old) = self.both(policy, &moved);
        let mut keys: Vec<String> = keys.iter().map(|key| (*key).to_owned()).collect();
        keys.sort();
        assert_eq!(old, keys, "{} {path:?}: the producer", self.record);
        assert_eq!(found, old, "{} {path:?}: (new | old)", self.record);
    }
}

/// Every key the type ranks, as the shipped policy has a rule for it.
pub(super) fn rule_keys(policy: &EffectivePolicy, family: &str) -> BTreeSet<String> {
    policy
        .section(family, None, None)
        .profile()
        .entries()
        .iter()
        .map(|(path, _)| path.to_string())
        .collect()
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
        // The rank runs from looser to stricter, so "no looser than the default" is `at_least`.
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
            rule_lines::<RosterSettings>("", &|key| key != "usage.keep"),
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

fn read<T: FromValue>(value: &Value) -> T {
    T::from_value(value).expect("a record that reads")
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
    use crate::directorates::m::config::{RegistryRecord, StoredRecord, UnexRecord};
    use crate::directorates::m::roster::RosterSettings;

    Family::<UnexRecord> {
        record: ConfigRecord::Unex,
        key: ConfigRecord::SINGLETON_KEY,
        base: || UnexRecord::default().to_value().unwrap(),
        old: |value| read::<UnexRecord>(value).weakenings(),
        old_key: |line| strip("unex", line),
        unlisted: &[],
        view: PhantomData,
    }
    .sweep(policy);
    Family::<RegistryRecord> {
        record: ConfigRecord::Registry,
        key: ConfigRecord::SINGLETON_KEY,
        base: || RegistryRecord::default().to_value().unwrap(),
        old: |value| read::<RegistryRecord>(value).weakenings(),
        old_key: |line| strip("registry", line),
        // It paces a write and bounds nothing a person sends.
        unlisted: &["provider.replace_retry"],
        view: PhantomData,
    }
    .sweep(policy);
    Family::<RosterSettings> {
        record: ConfigRecord::Roster,
        key: ConfigRecord::SINGLETON_KEY,
        base: || RosterSettings::default().to_value().unwrap(),
        old: |value| read::<RosterSettings>(value).weakenings(),
        old_key: |line| strip("roster", line),
        unlisted: &["usage.keep"],
        view: PhantomData,
    }
    .sweep(policy);
    Family::<super::views::AssistantKeys> {
        record: ConfigRecord::Assistant,
        key: ConfigRecord::SINGLETON_KEY,
        base: || AssistantSettings::default().to_value().unwrap(),
        old: |value| read::<AssistantSettings>(value).weakenings(),
        old_key: |line| strip("assistant", line),
        unlisted: &[],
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
        old: |value| {
            Compartment::from_definition("c1", &StoredRecord::from_value(value).unwrap())
                .unwrap()
                .weakenings()
        },
        old_key: |line| {
            let after = line.split_once(": ").map_or(line, |(_, rest)| rest);
            strip("", after)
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
    use crate::directorates::registry::cables::CableConfig;

    let settings = ConfigRecord::SINGLETON_KEY;

    let cables = Family::<super::views::CableKeys> {
        record: ConfigRecord::Cables,
        key: settings,
        base: || Map::new().into(),
        old: |value| read::<CableConfig>(value).weakenings(),
        old_key: |line| strip("cables", line.split_whitespace().nth(1).unwrap_or_default()),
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
        old: |value| read::<AssistantSettings>(value).weakenings(),
        old_key: |line| strip("assistant", line),
        unlisted: &[],
        view: PhantomData,
    };
    for key in [
        "allow_elevated",
        "allow_beside_local_missions",
        "unsandboxed_scripts",
        "skills_allow_tools",
    ] {
        assistant.case(policy, &[key], &flag(true), &[key]);
        assistant.case(policy, &[key], &flag(false), &[]);
    }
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
        old: |value| read::<UnexRecord>(value).weakenings(),
        old_key: |line| strip("unex", line),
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

    let registry = Family::<RegistryRecord> {
        record: ConfigRecord::Registry,
        key: settings,
        base: || RegistryRecord::default().to_value().unwrap(),
        old: |value| read::<RegistryRecord>(value).weakenings(),
        old_key: |line| strip("registry", line),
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
        old: |value| read::<ReviewPolicy>(value).weakenings(),
        old_key: |line| strip("review", line),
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
            .map(|difference| format!("{} differs", difference.setting))
            .collect()
    }
    let tls = Family::<Policy> {
        record: ConfigRecord::Tls,
        key: ConfigRecord::SINGLETON_KEY,
        base: || value_of(&Policy::default()),
        old: lines,
        old_key: |line| strip("", line),
        unlisted: &[],
        view: std::marker::PhantomData,
    };
    let (found, old) = tls.both(policy, &(tls.base)());
    assert_eq!(
        (found, old),
        (vec![], vec![]),
        "the default policy gives none"
    );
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
        let (found, old) = tls.both(policy, &value_of(&moved));
        assert!(!old.is_empty(), "{what}: the producer lists it");
        assert_eq!(found, old, "{what}: (new | old)");
    }
}

/// The `operation` family: the `issues` table of a stored Operation.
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
        old: |value| {
            let operation = TryAsRef::<Map>::try_as_ref(value).unwrap();
            read::<IssuePolicy>(operation.get("issues").unwrap()).weakenings()
        },
        old_key: |line| strip("", line),
        unlisted: &[],
        view: std::marker::PhantomData,
    }
}

/// The words of an Operation's issue policy.
pub(super) fn operation_cases(policy: &Judges) {
    let operation = operation();
    for (key, loose, strict) in [
        ("preset", "licensed", "strict"),
        ("on_secret", "redact", "refuse"),
        ("links", "any", "tracker"),
        ("create", "direct", "propose"),
    ] {
        let place = format!("issues.{key}");
        operation.case(policy, &["issues", key], &text(loose), &[&place]);
        operation.case(policy, &["issues", key], &text(strict), &[]);
    }
    // `off` writes nothing, so it was never listed.
    operation.case(policy, &["issues", "create"], &text("off"), &[]);
}
