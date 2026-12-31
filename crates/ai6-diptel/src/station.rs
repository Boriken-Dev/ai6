//! What a Station sends to Universal Exports, each body declared once.
//!
//! The Station writes these and the gateway reads the same type, so a field added on one side
//! cannot be missed on the other. Each derives guatiao's value and schema, and serde's
//! `Serialize` and `Deserialize`, which fix the JSON spelling both sides have always used: a
//! reader keeps ignoring keys it does not know, and an absent key reads as its default.
//!
//! [`CheckIn`] is the part of a Station's check-in that holds plain data. The Registry keeps the
//! common keys alongside AI6-specific records such as Theaters and the Mission queue.

use std::collections::BTreeMap;

use guatiao::{FromValue, Schema, ToValue};
use serde::{Deserialize, Serialize};

/// The check-in key under which a Station publishes [`PublishedSources`].
pub const SOURCE_FACTS_KEY: &str = "source_facts";

/// What a Station publishes at check-in of one Source instance, so a gateway that loads no
/// Source provider can name its page and intake labels. It carries no credential: no variable
/// name and no value.
#[non_exhaustive]
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema,
)]
pub struct PublishedSource {
    /// The Source provider's ID: `github`, `gitlab`, `jira`.
    pub provider: String,
    /// The `https` page of the repository or project, or a Jira site's root.
    #[serde(default)]
    pub web: Option<String>,
    /// The project's key at the tracker, when it has one.
    #[serde(default)]
    pub project: Option<String>,
    /// The labels an item needs to be taken in.
    #[serde(default)]
    #[map(default)]
    pub intake_labels: Vec<String>,
}

impl PublishedSource {
    /// A published instance of `provider` with nothing else said of it.
    pub fn new(provider: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            ..Self::default()
        }
    }

    /// With its page.
    #[must_use]
    pub fn web(mut self, web: Option<String>) -> Self {
        self.web = web;
        self
    }

    /// With its project's key.
    #[must_use]
    pub fn project(mut self, project: Option<String>) -> Self {
        self.project = project;
        self
    }

    /// With the labels an item needs to be taken in.
    #[must_use]
    pub fn intake_labels(mut self, labels: Vec<String>) -> Self {
        self.intake_labels = labels;
        self
    }
}

/// An Operation's published Source instances by Operation ID, then instance name.
pub type PublishedSources = BTreeMap<String, BTreeMap<String, PublishedSource>>;

/// The plain-data keys of a Station's check-in. A key a Station leaves out reads as its
/// default; one that holds another type refuses the check-in, naming the key.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToValue, FromValue, Schema)]
pub struct CheckIn {
    /// The Station's host name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "named::host"
    )]
    pub host: Option<String>,
    /// The operating system it runs on.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "named::platform"
    )]
    pub platform: Option<String>,
    /// Its process ID.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "named::process_id"
    )]
    pub process_id: Option<u32>,
    /// Its roles.
    #[serde(default, deserialize_with = "named::roles")]
    #[map(default)]
    pub roles: Vec<String>,
    /// How many Missions it runs at once; 0 for a Station that runs none.
    #[serde(default, deserialize_with = "named::capacity")]
    #[map(default)]
    pub capacity: usize,
    /// How many Runs it has running.
    #[serde(default, deserialize_with = "named::running")]
    #[map(default)]
    pub running: usize,
    /// Its labels.
    #[serde(default, deserialize_with = "named::labels")]
    #[map(default)]
    pub labels: BTreeMap<String, String>,
    /// The Operations whose checkout it has.
    #[serde(default, deserialize_with = "named::operations")]
    #[map(default)]
    pub operations: Vec<String>,
    /// The AgentHandler providers it can run; absent when it did not report them.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "named::handlers"
    )]
    pub handlers: Option<Vec<String>>,
    /// Every Operation it may place a Mission of, which is wider than `operations`.
    #[serde(default, deserialize_with = "named::runnable_operations")]
    #[map(default)]
    pub runnable_operations: Vec<String>,
    /// Every roster Operation's ancestors, nearest first; absent when they did not fit the
    /// check-in's budget.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "named::operation_lineage"
    )]
    pub operation_lineage: Option<BTreeMap<String, Vec<String>>>,
    /// The names Operations are called by.
    #[serde(default, deserialize_with = "named::operation_names")]
    #[map(default)]
    pub operation_names: BTreeMap<String, String>,
    /// For each Operation with a checkout and no repository address, what a person is told: its
    /// branches cannot be checked, and the checkout's `origin` (redacted) to confirm. Empty when
    /// every Operation has one.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "named::repository_notes"
    )]
    #[map(default, skip_serializing_if = BTreeMap::is_empty)]
    pub repository_notes: BTreeMap<String, String>,
    /// What the Source providers say of each instance; absent when it did not fit the
    /// check-in's budget.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "named::source_facts"
    )]
    pub source_facts: Option<PublishedSources>,
    /// What judging the Station's configuration against its effective policy found, plus runtime
    /// notices.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "named::settings"
    )]
    pub settings: Option<SettingsStatus>,
}

/// One rule from a policy layer, as a finding carries it.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema,
)]
pub struct RuleView {
    /// Expectation kind (`equal`, `at_least`, `at_most`, `within`, `one_of`, `subset_of`,
    /// `items_equal`, `required`, `absent`, `arms`, `any`).
    pub expect: String,
    /// Comparison value text for scalar or range rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Allowed or expected items for list rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default, skip_serializing_if = Vec::is_empty)]
    pub values: Vec<String>,
    /// Which way the setting's values rank, for `at_least` and `at_most`: `ascending` when a larger
    /// value ranks higher, `descending` when a smaller one does. Absent for every other rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<String>,
}

/// A rule's value that is a name of the code, in words.
fn words(value: &str) -> &str {
    match value {
        "none_or_verified" => "a verified database connection, or none",
        "compartments" => "Compartments to decide what crosses an Operation",
        other => other,
    }
}

/// `a`, `a or b`, `a, b or c`.
fn either(values: &[String]) -> String {
    match values {
        [first @ .., last] if !first.is_empty() => format!("{} or {last}", first.join(", ")),
        _ => values.concat(),
    }
}

/// `at most 24h`; a bound that is the largest a number can be asks for a limit and not for its size.
fn at_most(bound: &str) -> String {
    if bound.starts_with("18446744073709551615") {
        "a limit of any size".to_owned()
    } else {
        format!("at most {bound}")
    }
}

/// `at least 8`; the smallest step above nothing (a nanosecond, a millionth) is `more than 0`.
fn at_least(bound: &str) -> String {
    if matches!(bound, "1ns" | "0.000001") {
        "more than 0".to_owned()
    } else {
        format!("at least {bound}")
    }
}

impl RuleView {
    /// What the rule expects, in a clause that follows "the policy expects": `none`, `at most 24h`,
    /// `one of a, b or c`. A rule along a rank is worded by the size of the value: `at_least = "24h"`
    /// of a time where the shorter ranks higher reads `at most 24h`.
    #[must_use]
    pub fn expectation(&self) -> String {
        let value = self.value.as_deref().unwrap_or("");
        // A list rule names its entries in `values`; one with a single entry may name it in `value`.
        let single = [value.to_owned()];
        let entries: &[String] = if self.values.is_empty() && !value.is_empty() {
            &single
        } else {
            &self.values
        };
        match self.expect.as_str() {
            "equal" if value.is_empty() => "an empty value".to_owned(),
            "equal" => words(value).to_owned(),
            "within" => match value.split_once("..").unwrap_or((value, "")) {
                ("", "") => "any value".to_owned(),
                (low, "") => at_least(low),
                ("", high) => at_most(high),
                (low, high) => format!("a value from {low} to {high}"),
            },
            "one_of" if entries.is_empty() => "no value".to_owned(),
            "one_of" if entries.len() == 1 => entries.concat(),
            "one_of" => format!("one of {}", either(entries)),
            "at_least" => match self.rank.as_deref() {
                Some("ascending") => at_least(value),
                Some("descending") => at_most(value),
                _ => format!("{value} or what ranks above it"),
            },
            "at_most" => match self.rank.as_deref() {
                Some("ascending") => format!("{}, or nothing set", at_most(value)),
                Some("descending") => format!("{}, or nothing set", at_least(value)),
                _ => format!("{value} or what ranks below it"),
            },
            "subset_of" | "items_equal" if entries.is_empty() => "an empty list".to_owned(),
            "subset_of" => format!("only entries from {}", either(entries)),
            "items_equal" => format!("exactly these entries: {}", entries.join(", ")),
            "required" => "a value to be set".to_owned(),
            "absent" => "no value to be set".to_owned(),
            "arms" if entries.is_empty() => "no form".to_owned(),
            "arms" if entries.len() == 1 => format!("the form to be {}", entries.concat()),
            "arms" => format!("the form to be one of {}", either(entries)),
            // An operator a newer Station has: its own name, as words.
            other => {
                let shown = if value.is_empty() {
                    self.values.join(", ")
                } else {
                    value.to_owned()
                };
                format!("{} {shown}", other.replace('_', " "))
                    .trim_end()
                    .to_owned()
            }
        }
    }

    /// What a person reads of the rule: `The policy default expects none. Set in the install layer.`
    /// Outer Office words it the same; `tests/vectors/rule_sentences.txt` holds both to one text.
    #[must_use]
    pub fn sentence(&self, policy: &str, layer: &str) -> String {
        let whose = if policy.is_empty() {
            "The policy".to_owned()
        } else {
            format!("The policy {policy}")
        };
        let head = if self.expect == "any" {
            format!("{whose} accepts any value.")
        } else {
            format!("{whose} expects {}.", self.expectation())
        };
        if layer.is_empty() {
            head
        } else {
            format!("{head} Set in the {layer} layer.")
        }
    }
}

/// One setting outside the Station's effective policy.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema,
)]
pub struct SettingFinding {
    /// Effective policy name (`default`, `open`, or a named policy).
    pub policy: String,
    /// Policy layer that supplied the rule (`install`, `system`, or `record`).
    pub layer: String,
    /// Section name (`station`, `operation:G`, `facts`, `provider:agent/claude`, ...).
    pub section: String,
    /// Key path inside the section.
    pub key: String,
    /// Display string of the judged value, masking secrets as `Type(***)`.
    pub value: String,
    /// The value as a person writes it (`true`, `[a, b]`, `1024 bytes`, `***`), which the
    /// sentences show. Empty from a Station that does not send it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[map(default, skip_serializing_if = String::is_empty)]
    pub written: String,
    /// Rule that was unmet.
    pub rule: RuleView,
    /// Optional rule note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Machine reason in snake_case (`differs`, `below_rank`, ...).
    pub reason: String,
    /// Configured action (`report` or `refuse`).
    pub response: String,
}

impl SettingFinding {
    /// Where the value is, what the policy expects ([`RuleView::sentence`]) and the rule's note.
    fn place_and_rule(&self) -> String {
        let note = self
            .note
            .as_deref()
            .map(|note| format!(" Note: {note}"))
            .unwrap_or_default();
        format!(
            "{} {} is {}. {}{note}",
            self.section,
            self.key,
            self.written_value(),
            self.rule.sentence(&self.policy, &self.layer)
        )
    }

    /// [`written`](Self::written), or [`value`](Self::value) when a Station sent none.
    #[must_use]
    pub fn written_value(&self) -> &str {
        if self.written.is_empty() {
            &self.value
        } else {
            &self.written
        }
    }

    /// The finding as sentences, built from the data and never parsed back.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "outside policy {:?}: {}",
            self.policy,
            self.place_and_rule()
        )
    }

    /// The sentences for a finding whose rule refuses, naming the policy, section, key, rule and
    /// layer.
    #[must_use]
    pub fn refusal_line(&self) -> String {
        format!(
            "refused by policy {:?}: {}",
            self.policy,
            self.place_and_rule()
        )
    }
}

/// How an operator should see a settings notice.
#[derive(
    Clone,
    Copy,
    Debug,
    Deserialize,
    Eq,
    Hash,
    Ord,
    PartialEq,
    PartialOrd,
    Serialize,
    ToValue,
    FromValue,
    Schema,
)]
#[serde(rename_all = "snake_case")]
#[map(rename_all = "snake_case")]
pub enum SettingsClass {
    /// A value the person chose that differs from its default.
    Configured,
    /// A value that widens what can be reached.
    RiskStatus,
    /// A value the application could not apply, or an exposure it found unasked.
    Fallback,
}

/// What a settings notice states about its setting.
#[derive(
    Clone,
    Debug,
    Deserialize,
    Eq,
    Hash,
    Ord,
    PartialEq,
    PartialOrd,
    Serialize,
    ToValue,
    FromValue,
    Schema,
)]
#[serde(rename_all = "snake_case")]
#[map(rename_all = "snake_case")]
pub enum NoticeKind {
    /// The setting holds a value other than its default.
    NonDefault,
    /// A connection is not encrypted.
    Unencrypted,
    /// A file is readable by users other than its owner.
    OpenToOthers,
    /// Files that were open to others were made readable by their owner alone.
    MadePrivate,
    /// A library is pinned by a SHA-1 digest.
    PinnedBySha1,
    /// A provider library loaded although no pin accepts it.
    PluginUnpinned,
    /// A provider library loaded although its digest differs from its pin.
    PluginMismatch,
    /// The setting is held by another layer and is not applied.
    NotApplied,
    /// Something the application needs could not be used.
    Unavailable,
    /// A kind a newer sender names and this reader does not know.
    #[serde(untagged)]
    #[map(other)]
    Other(String),
}

/// One fact about a setting, for a person to read: a producer states its class, setting, value and
/// default, and the sentence is made from them by [`line`](Self::line) and never read back.
#[derive(
    Clone,
    Debug,
    Deserialize,
    Eq,
    Hash,
    Ord,
    PartialEq,
    PartialOrd,
    Serialize,
    ToValue,
    FromValue,
    Schema,
)]
pub struct SettingsNotice {
    /// The reason this notice is shown.
    pub class: SettingsClass,
    /// What the notice states.
    pub kind: NoticeKind,
    /// The setting the notice is about, or the thing it names when it is not one setting.
    pub path: String,
    /// The effective value, as it is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The default the value is compared with, as it is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// Why it matters, or what went wrong.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The Run, Theater or file the notice is scoped to, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

impl SettingsNotice {
    /// A notice of `class` and `kind` about the setting `path`.
    #[must_use]
    pub fn new(class: SettingsClass, kind: NoticeKind, path: impl Into<String>) -> Self {
        Self {
            class,
            kind,
            path: path.into(),
            value: None,
            default: None,
            detail: None,
            scope: None,
        }
    }

    /// A configured choice: `path` holds `value` where `default` is the default.
    #[must_use]
    pub fn non_default(
        path: impl Into<String>,
        value: impl std::fmt::Display,
        default: impl std::fmt::Display,
    ) -> Self {
        Self::new(SettingsClass::Configured, NoticeKind::NonDefault, path)
            .value(value)
            .default_value(default)
    }

    /// A setting that widens what can be reached.
    #[must_use]
    pub fn risk(kind: NoticeKind, path: impl Into<String>) -> Self {
        Self::new(SettingsClass::RiskStatus, kind, path)
    }

    /// A setting the application could not apply, or an exposure it found unasked.
    #[must_use]
    pub fn fallback(kind: NoticeKind, path: impl Into<String>) -> Self {
        Self::new(SettingsClass::Fallback, kind, path)
    }

    /// Sets the effective value.
    #[must_use]
    pub fn value(mut self, value: impl std::fmt::Display) -> Self {
        self.value = Some(value.to_string());
        self
    }

    /// Sets the default the value is compared with.
    #[must_use]
    pub fn default_value(mut self, default: impl std::fmt::Display) -> Self {
        self.default = Some(default.to_string());
        self
    }

    /// Sets why it matters, or what went wrong.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Names the Run, Theater or file the notice is scoped to.
    #[must_use]
    pub fn in_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }

    /// The notice as a sentence, made from its fields: `SCOPE: PATH = VALUE (default: DEFAULT):
    /// DETAIL`, each part only when the notice has it.
    #[must_use]
    pub fn line(&self) -> String {
        let mut line = String::new();
        if let Some(scope) = &self.scope {
            line.push_str(scope);
            line.push_str(": ");
        }
        line.push_str(&self.path);
        if let Some(value) = &self.value {
            line.push_str(" = ");
            line.push_str(value);
        }
        if let Some(default) = &self.default {
            line.push_str(" (default: ");
            line.push_str(default);
            line.push(')');
        }
        if let Some(detail) = &self.detail {
            line.push_str(": ");
            line.push_str(detail);
        }
        line
    }
}

/// What judging a Station's settings produced, plus runtime notices.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema,
)]
pub struct SettingsStatus {
    /// Effective policy name (`default`, `open`, or a named policy).
    pub policy: String,
    /// Every finding outside the effective policy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default, skip_serializing_if = Vec::is_empty)]
    pub findings: Vec<SettingFinding>,
    /// Runtime notices (unreadable files, non-default runtime states, permission warnings).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[map(default, skip_serializing_if = Vec::is_empty)]
    pub notices: Vec<SettingsNotice>,
}

/// A key that holds another type refuses the check-in, naming the key.
macro_rules! named_keys {
    ($($key:ident),+ $(,)?) => {
        mod named {
            use serde::{Deserialize, Deserializer, de::Error as _};
            $(
                pub(super) fn $key<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
                    deserializer: D,
                ) -> Result<T, D::Error> {
                    T::deserialize(deserializer).map_err(|error| {
                        D::Error::custom(format_args!("{}: {error}", stringify!($key)))
                    })
                }
            )+
        }
    };
}

named_keys!(
    host,
    platform,
    process_id,
    roles,
    capacity,
    running,
    labels,
    operations,
    handlers,
    runnable_operations,
    operation_lineage,
    operation_names,
    repository_notes,
    source_facts,
    settings
);

/// The gateway's answer to a Run's registration.
#[non_exhaustive]
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema,
)]
pub struct RunRegistered {
    /// The sequence number of the next event of the Run the gateway takes.
    pub next_sequence: u64,
    /// The most terminal output the gateway takes in one event of this Run.
    #[serde(default)]
    pub terminal_bytes: Option<u64>,
}

impl RunRegistered {
    /// An answer with the next sequence and the terminal-output limit.
    pub fn new(next_sequence: u64, terminal_bytes: Option<u64>) -> Self {
        Self {
            next_sequence,
            terminal_bytes,
        }
    }
}

/// The state a Station reports for a Run's Mission.
#[non_exhaustive]
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema,
)]
pub struct LifecycleReport {
    /// The Operation that owns the Mission.
    pub operation_id: String,
    /// The Mission.
    pub mission_id: String,
    /// The Mission's state, as a [`RunState`](crate::RunState) word.
    pub state: String,
    /// Why AI6 holds it in that state, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl LifecycleReport {
    /// A report of `state` for a Mission of an Operation.
    pub fn new(
        operation_id: impl Into<String>,
        mission_id: impl Into<String>,
        state: impl Into<String>,
        reason: Option<String>,
    ) -> Self {
        Self {
            operation_id: operation_id.into(),
            mission_id: mission_id.into(),
            state: state.into(),
            reason,
        }
    }
}

/// What a Station did with an operator control, reported back to the gateway.
#[non_exhaustive]
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema,
)]
#[serde(deny_unknown_fields)]
pub struct ControlReport {
    /// The reporting Station.
    pub station: String,
    /// `applied` or `rejected`.
    pub outcome: String,
    /// The Mission's state afterwards, when the Station has the Mission.
    #[serde(default)]
    pub state: Option<String>,
    /// Why a control was rejected; AI6's own wording, never provider or Agent text.
    #[serde(default)]
    pub reason: Option<String>,
}

impl ControlReport {
    /// A report from `station` of `outcome`.
    pub fn new(
        station: impl Into<String>,
        outcome: impl Into<String>,
        state: Option<String>,
        reason: Option<String>,
    ) -> Self {
        Self {
            station: station.into(),
            outcome: outcome.into(),
            state,
            reason,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json<T: Serialize>(value: &T) -> String {
        serde_json::to_string(value).unwrap()
    }

    #[test]
    fn a_check_in_keeps_the_wire_older_peers_read() {
        let check_in = CheckIn {
            host: Some("h".to_owned()),
            platform: Some("linux".to_owned()),
            process_id: Some(7),
            roles: vec!["execution".to_owned()],
            capacity: 2,
            running: 1,
            labels: BTreeMap::from([("site".to_owned(), "a".to_owned())]),
            operations: vec!["G".to_owned()],
            handlers: None,
            runnable_operations: vec!["G".to_owned()],
            operation_lineage: Some(BTreeMap::from([("G".to_owned(), Vec::new())])),
            operation_names: BTreeMap::from([("G".to_owned(), "guatiao".to_owned())]),
            source_facts: None,
            ..CheckIn::default()
        };
        assert_eq!(
            json(&check_in),
            concat!(
                r#"{"host":"h","platform":"linux","process_id":7,"roles":["execution"],"#,
                r#""capacity":2,"running":1,"labels":{"site":"a"},"operations":["G"],"#,
                r#""runnable_operations":["G"],"#,
                r#""operation_lineage":{"G":[]},"operation_names":{"G":"guatiao"}}"#
            )
        );
    }

    #[test]
    fn a_check_in_refuses_a_key_of_the_wrong_type_naming_it() {
        let written = serde_json::to_value(CheckIn {
            roles: vec!["head".to_owned()],
            capacity: 3,
            ..CheckIn::default()
        })
        .unwrap();
        for (key, odd) in [
            ("running", serde_json::json!("many")),
            ("labels", serde_json::json!(["not", "a", "map"])),
            ("roles", serde_json::Value::Null),
        ] {
            let mut info = written.clone();
            info[key] = odd;
            let refused = serde_json::from_value::<CheckIn>(info)
                .unwrap_err()
                .to_string();
            assert!(refused.starts_with(&format!("{key}: ")), "{refused}");
        }
        // A key this build does not have is passed over.
        let mut info = written;
        info["theaters"] = serde_json::json!([{"id": "local"}]);
        let read: CheckIn = serde_json::from_value(info).unwrap();
        assert_eq!(read.capacity, 3);
    }

    #[test]
    fn a_check_in_is_one_value_and_one_schema() {
        let value = CheckIn {
            capacity: 4,
            ..CheckIn::default()
        };
        let tree = guatiao::ToValue::to_value_in(&value, guatiao::Alloc::rust()).unwrap();
        assert_eq!(<CheckIn as FromValue>::from_value(&tree).unwrap(), value);
        let schema = CheckIn::schema().unwrap();
        let schema = <&guatiao::Map>::try_from(&schema).unwrap();
        let properties = <&guatiao::Map>::try_from(schema.get("properties").unwrap()).unwrap();
        assert!(properties.get("runnable_operations").is_some());
        assert!(properties.get("source_facts").is_some());
    }

    #[test]
    fn a_published_source_keeps_its_wire() {
        let source = PublishedSource::new("github")
            .web(Some("https://github.example/o/r".to_owned()))
            .intake_labels(vec!["ai6:go".to_owned()]);
        assert_eq!(
            json(&source),
            r#"{"provider":"github","web":"https://github.example/o/r","project":null,"intake_labels":["ai6:go"]}"#
        );
        let older: PublishedSource = serde_json::from_str(r#"{"provider":"jira"}"#).unwrap();
        assert_eq!(older, PublishedSource::new("jira"));
    }

    #[test]
    fn a_rule_reads_as_the_sentence_both_sides_are_held_to() {
        let mut seen = 0;
        for line in include_str!("../tests/vectors/rule_sentences.txt").lines() {
            if line.starts_with('#') {
                continue;
            }
            let [expect, value, values, rank, policy, layer, sentence] =
                line.splitn(7, '|').collect::<Vec<_>>()[..]
            else {
                panic!("seven parts: {line}")
            };
            let text = |part: &str| (!part.is_empty()).then(|| part.to_owned());
            let rule = RuleView {
                expect: expect.to_owned(),
                value: text(value),
                values: values
                    .split(',')
                    .filter(|entry| !entry.is_empty())
                    .map(str::to_owned)
                    .collect(),
                rank: text(rank),
            };
            assert_eq!(rule.sentence(policy, layer), sentence, "{line}");
            seen += 1;
        }
        assert_eq!(seen, 37);
    }

    #[test]
    fn the_reports_keep_the_wire_older_peers_read() {
        assert_eq!(
            json(&LifecycleReport::new("op", "m", "working", None)),
            r#"{"operation_id":"op","mission_id":"m","state":"working"}"#
        );
        assert_eq!(
            json(&LifecycleReport::new(
                "op",
                "m",
                "parked",
                Some("budget".into())
            )),
            r#"{"operation_id":"op","mission_id":"m","state":"parked","reason":"budget"}"#
        );
        assert_eq!(
            json(&ControlReport::new(
                "s",
                "rejected",
                None,
                Some("no".into())
            )),
            r#"{"station":"s","outcome":"rejected","state":null,"reason":"no"}"#
        );
        assert_eq!(
            json(&RunRegistered::new(3, Some(65_536))),
            r#"{"next_sequence":3,"terminal_bytes":65536}"#
        );
        let older: RunRegistered = serde_json::from_str(r#"{"next_sequence":1}"#).unwrap();
        assert_eq!(older.terminal_bytes, None);
        assert!(
            serde_json::from_str::<ControlReport>(r#"{"station":"s","outcome":"applied","x":1}"#)
                .is_err()
        );
    }
}
