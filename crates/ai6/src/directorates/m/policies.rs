//! Policies: named data a setting is compared against, and the findings that comparison makes.
//!
//! AI6 does not judge a setting; a person's policy does. A policy is a set of rules per section,
//! each a coqui-builder [`Rule`] (what a key may hold, and whether a value outside it is only
//! reported or refused) with an optional note in the person's words. Three layers hold them:
//!
//! 1. the **install**: the shipped policies `default` and `open` and the install's limits, data
//!    compiled in from `crates/ai6/policies/`;
//! 2. the **system file**, `policies.cfg` beside the bootstrap file or the one `policies_file`
//!    names: limits only;
//! 3. the **record**: the root `policies` record, which names the policy in use (`use`) and holds
//!    the person's own.
//!
//! Only `limits` bind. A rule a layer's limits hold with `on_unmet = "refuse"` fixes its key: no
//! lower layer may write a rule there, and a record that tries is refused with the layer named.
//! A rule a layer's limits hold with `report`, and every rule of a shipped policy, is a default the
//! lower layers replace. [`PolicyLayers::effective`] builds the one policy the whole application is
//! judged against, and [`EffectivePolicy::judge_record`] judges a stored record of a family
//! against it and answers [`SettingFinding`]s, data a caller shows or acts on.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::SystemTime;

use coqui_builder::{Describe, Expect, Finding, KeyPath, Profile, Reason, Report, Rule};
use guatiao::{FromValue, Schema, ToValue, Value};
use guatiao_builder::ValueView;

use crate::bootstrap::format::{self, Format};
use crate::directorates::m::config::{
    ConfigRecord, ConfigSnapshot, RegistryRecord, StationRuntime, UnexRecord,
};
use crate::directorates::m::roster::RosterSettings;
use crate::directorates::m::theaters::Theaters;
use crate::station::settings_status::{NoticeKind, SettingsNotice};

/// The shipped policy a record uses until it says otherwise.
pub const DEFAULT_POLICY: &str = "default";

/// The name of the system file looked for beside the bootstrap file.
pub const SYSTEM_FILE_NAME: &str = "policies.cfg";

const SHIPPED_DEFAULT: &str = include_str!("../../../policies/default.toml");
const SHIPPED_ATTENDED: &str = include_str!("../../../policies/attended.toml");
const SHIPPED_OPEN: &str = include_str!("../../../policies/open.toml");
const SHIPPED_LIMITS: &str = include_str!("../../../policies/limits.toml");

/// How a rule's unmet answer is acted on.
#[non_exhaustive]
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub enum OnUnmet {
    /// The value is listed; nothing is stopped. The default.
    #[default]
    #[map(rename = "report")]
    Report,
    /// The value is not applied, or the process does not start.
    #[map(rename = "refuse")]
    Refuse,
}

/// What a rule expects of a key, as coqui-builder's [`Expect`] names it.
#[non_exhaustive]
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub enum RuleKind {
    /// The key holds `value`.
    #[map(rename = "equal")]
    Equal,
    /// The key is at least `min` and at most `max`, either left out.
    #[map(rename = "within")]
    Within,
    /// The key holds one of `values`.
    #[map(rename = "one_of")]
    OneOf,
    /// The key ranks at or above `value` along the setting's declared rank.
    #[map(rename = "at_least")]
    AtLeast,
    /// The key ranks at or below `value` along the setting's declared rank.
    #[map(rename = "at_most")]
    AtMost,
    /// Every item of the list is one of `values`.
    #[map(rename = "subset_of")]
    SubsetOf,
    /// The list is exactly `values`.
    #[map(rename = "items_equal")]
    ItemsEqual,
    /// The key is set.
    #[map(rename = "required")]
    Required,
    /// The key is not set.
    #[map(rename = "absent")]
    Absent,
    /// The variant's arm is one of `values`.
    #[map(rename = "arms")]
    Arms,
    /// Nothing is expected: the key's inherited rule is dropped.
    #[map(rename = "any")]
    Any,
}

/// One rule of a policy: what a key may hold, what a value outside it asks for, and why.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    PartialEq,
    ToValue,
    FromValue,
    Schema,
    guatiao_intake::Form,
    coqui_builder::Describe,
)]
#[map(deny_unknown_fields)]
pub struct PolicyRule {
    /// What the key is expected to hold.
    #[schema(title = "Expects")]
    pub expect: RuleKind,
    /// The text `equal`, `at_least` and `at_most` compare with.
    #[schema(title = "Value")]
    pub value: Option<String>,
    /// The texts `one_of`, `subset_of`, `items_equal` and `arms` name.
    #[schema(title = "Values")]
    pub values: Option<Vec<String>>,
    /// The lower end of `within`.
    #[schema(title = "At least")]
    pub min: Option<String>,
    /// The upper end of `within`.
    #[schema(title = "At most")]
    pub max: Option<String>,
    /// What a value outside the rule asks for. Default: `report`.
    #[schema(title = "When it is not met")]
    pub on_unmet: Option<OnUnmet>,
    /// The person's own words, shown beside a finding.
    #[schema(title = "Why")]
    pub note: Option<String>,
}

impl PolicyRule {
    /// A rule expecting `expect`, reporting, with no note.
    #[must_use]
    pub fn new(expect: RuleKind) -> Self {
        Self {
            expect,
            value: None,
            values: None,
            min: None,
            max: None,
            on_unmet: None,
            note: None,
        }
    }

    /// The rule as coqui-builder holds it.
    ///
    /// # Errors
    ///
    /// A sentence naming what the kind needs and the rule lacks.
    pub fn to_rule(&self) -> Result<Rule, String> {
        let value = || {
            self.value
                .clone()
                .ok_or_else(|| "it needs a `value`".to_owned())
        };
        let values = || {
            self.values
                .clone()
                .ok_or_else(|| "it needs `values`".to_owned())
        };
        let expect = match self.expect {
            RuleKind::Equal => Expect::Equal(value()?),
            RuleKind::Within => {
                if self.min.is_none() && self.max.is_none() {
                    return Err("it needs `min`, `max` or both".to_owned());
                }
                Expect::Within {
                    min: self.min.clone(),
                    max: self.max.clone(),
                }
            }
            RuleKind::OneOf => Expect::OneOf(values()?),
            RuleKind::AtLeast => Expect::AtLeast(value()?),
            RuleKind::AtMost => Expect::AtMost(value()?),
            RuleKind::SubsetOf => Expect::SubsetOf(values()?),
            RuleKind::ItemsEqual => Expect::ItemsEqual(values()?),
            RuleKind::Required => Expect::Required,
            RuleKind::Absent => Expect::Absent,
            RuleKind::Arms => Expect::Arms(values()?),
            RuleKind::Any => Expect::Any,
        };
        let rule = Rule::new(expect);
        Ok(match self.on_unmet.unwrap_or_default() {
            OnUnmet::Report => rule,
            OnUnmet::Refuse => rule.refusing(),
        })
    }
}

/// One policy of the record: rules per section, over the policy it derives from.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    ToValue,
    FromValue,
    Schema,
    guatiao_intake::Form,
    coqui_builder::Describe,
)]
#[map(deny_unknown_fields)]
pub struct PolicyRecord {
    /// What the policy is for.
    #[schema(title = "Description")]
    pub description: Option<String>,
    /// The policy these rules go over: its rules, then this one's, the later winning per key.
    #[map(rename = "from")]
    #[schema(title = "Derived from")]
    pub base: Option<String>,
    /// Section, then key, then rule.
    #[schema(title = "Rules")]
    #[map(default)]
    pub rules: BTreeMap<String, BTreeMap<String, PolicyRule>>,
}

fn default_policy_name() -> String {
    DEFAULT_POLICY.to_owned()
}

/// The root `policies` record: which policy is in use and the person's own.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    PartialEq,
    ToValue,
    FromValue,
    Schema,
    guatiao_intake::Form,
    coqui_builder::Describe,
)]
#[map(deny_unknown_fields)]
pub struct PoliciesRecord {
    /// The policy in use, shipped or one of `policy`. Default: `default`.
    #[map(rename = "use", default = default_policy_name())]
    #[schema(title = "Policy in use")]
    pub using: String,
    /// The person's own policies, by name. One named like a shipped policy replaces it.
    #[schema(title = "Policies")]
    #[map(default)]
    pub policy: BTreeMap<String, PolicyRecord>,
}

impl Default for PoliciesRecord {
    fn default() -> Self {
        Self {
            using: default_policy_name(),
            policy: BTreeMap::new(),
        }
    }
}

/// What a layer may not be gone beyond: the `[limits.<section>]` tables of the install and of the
/// system file.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct LimitsFile {
    /// Section, then key, then rule.
    #[schema(title = "Limits")]
    #[map(default)]
    pub limits: BTreeMap<String, BTreeMap<String, PolicyRule>>,
}

/// The layer a rule came from.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LayerName {
    /// A shipped policy or the install's limits.
    Install,
    /// The system file's limits.
    System,
    /// A policy of the `policies` record.
    Record,
}

impl LayerName {
    /// `install`, `system` or `record`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::System => "system",
            Self::Record => "record",
        }
    }

    /// Who holds a key this layer's limits fix, as a sentence names it.
    const fn holder(self) -> &'static str {
        match self {
            Self::Install => "the install's limits",
            Self::System => "the system file's limits",
            Self::Record => "the record",
        }
    }
}

impl fmt::Display for LayerName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Why a policy cannot be built or a record is not accepted.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    /// The policy (named by `use` or `from`) is neither shipped nor recorded.
    UnknownPolicy {
        /// Where the name was written.
        at: String,
        /// The name.
        name: String,
    },
    /// `from` leads back to a policy already followed.
    Loop {
        /// The policy the chain returned to.
        name: String,
    },
    /// A rule that cannot be held: a missing value, a key its section lacks, a text its field
    /// cannot read.
    Rule {
        /// `policy.<name>.rules.<section>."<key>"`, or `limits.<section>."<key>"`.
        at: String,
        /// Why.
        reason: String,
    },
    /// A section that names nothing.
    Section {
        /// Where it was written.
        at: String,
        /// The section.
        section: String,
    },
    /// A rule at a key a higher layer's limits fix.
    Held {
        /// Where the rule was written.
        at: String,
        /// The layer whose limits hold the key.
        layer: LayerName,
    },
    /// A shipped, system or record document that does not read.
    Document {
        /// What was read.
        what: String,
        /// Why it did not.
        reason: String,
    },
}

impl fmt::Display for PolicyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownPolicy { at, name } => {
                write!(formatter, "{at}: no policy named {name:?}")
            }
            Self::Loop { name } => write!(formatter, "policy {name:?} is derived from itself"),
            Self::Rule { at, reason } => write!(formatter, "{at}: {reason}"),
            Self::Section { at, section } => {
                write!(formatter, "{at}: {section:?} names no section")
            }
            Self::Held { at, layer } => write!(formatter, "{at} is held by {}", layer.holder()),
            Self::Document { what, reason } => write!(formatter, "{what}: {reason}"),
        }
    }
}

impl std::error::Error for PolicyError {}

fn document<T: FromValue>(what: &str, text: &str) -> Result<T, PolicyError> {
    let fail = |reason: String| PolicyError::Document {
        what: what.to_owned(),
        reason,
    };
    let value = format::parse_as(Format::Toml, text).map_err(|error| fail(error.to_string()))?;
    T::from_value(&value).map_err(|error| fail(error.to_string()))
}

/// What the install ships: the policies `default` and `open` and the install's limits.
#[derive(Debug, Clone, PartialEq)]
pub struct Install {
    policies: BTreeMap<String, PolicyRecord>,
    limits: LimitsFile,
}

impl Install {
    /// The data compiled into this build.
    ///
    /// # Errors
    ///
    /// A [`PolicyError::Document`] when a shipped document does not read; a test holds that never
    /// happens.
    pub fn shipped() -> Result<&'static Install, PolicyError> {
        static SHIPPED: OnceLock<Result<Install, PolicyError>> = OnceLock::new();
        SHIPPED
            .get_or_init(|| {
                Self::read(
                    SHIPPED_DEFAULT,
                    SHIPPED_ATTENDED,
                    SHIPPED_OPEN,
                    SHIPPED_LIMITS,
                )
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// An install made of these documents, for a packager's own and for tests.
    ///
    /// # Errors
    ///
    /// A [`PolicyError::Document`] for a document that does not read.
    pub fn read(
        default: &str,
        attended: &str,
        open: &str,
        limits: &str,
    ) -> Result<Install, PolicyError> {
        let mut policies = BTreeMap::new();
        policies.insert(
            DEFAULT_POLICY.to_owned(),
            document::<PolicyRecord>("the shipped policy `default`", default)?,
        );
        policies.insert(
            "attended".to_owned(),
            document::<PolicyRecord>("the shipped policy `attended`", attended)?,
        );
        policies.insert(
            "open".to_owned(),
            document::<PolicyRecord>("the shipped policy `open`", open)?,
        );
        Ok(Install {
            policies,
            limits: document::<LimitsFile>("the install's limits", limits)?,
        })
    }

    /// The shipped policy `name`.
    pub fn policy(&self, name: &str) -> Option<&PolicyRecord> {
        self.policies.get(name)
    }

    /// The names of the shipped policies.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.policies.keys().map(String::as_str)
    }
}

/// The system file: limits the machine's administrator holds, read at start and again when it
/// changes.
#[derive(Debug, Clone)]
pub struct SystemFile {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    limits: LimitsFile,
}

impl SystemFile {
    /// Where the system file is: `policies_file` (resolved by the bootstrap reader) when set,
    /// else [`SYSTEM_FILE_NAME`] in `bootstrap_dir`. `None` when neither names an existing file;
    /// a `policies_file` that does not exist is an error, since it was asked for.
    ///
    /// # Errors
    ///
    /// [`PolicyError::Document`] when `policies_file` names a file that is not there.
    pub fn locate(
        bootstrap_dir: Option<&Path>,
        policies_file: Option<&Path>,
    ) -> Result<Option<PathBuf>, PolicyError> {
        if let Some(path) = policies_file {
            return if path.is_file() {
                Ok(Some(path.to_owned()))
            } else {
                Err(PolicyError::Document {
                    what: path.display().to_string(),
                    reason: "the system policy file `policies_file` names is not there".to_owned(),
                })
            };
        }
        Ok(bootstrap_dir
            .map(|dir| dir.join(SYSTEM_FILE_NAME))
            .filter(|path| path.is_file()))
    }

    /// Reads the file at `path`, in any format the bootstrap file may be written in.
    ///
    /// # Errors
    ///
    /// [`PolicyError::Document`] when it cannot be read or does not hold a [`LimitsFile`].
    pub fn read(path: &Path) -> Result<Self, PolicyError> {
        let limits = crate::bootstrap::read_file::<LimitsFile>(path).map_err(|error| {
            PolicyError::Document {
                what: path.display().to_string(),
                reason: error.to_string(),
            }
        })?;
        Ok(Self {
            path: path.to_owned(),
            stamp: Self::stamp_of(path),
            limits,
        })
    }

    /// Finds and reads the system file; `None` when there is none.
    ///
    /// # Errors
    ///
    /// As [`locate`](Self::locate) and [`read`](Self::read).
    pub fn find(
        bootstrap_dir: Option<&Path>,
        policies_file: Option<&Path>,
    ) -> Result<Option<Self>, PolicyError> {
        Self::locate(bootstrap_dir, policies_file)?
            .map(|path| Self::read(&path))
            .transpose()
    }

    fn stamp_of(path: &Path) -> Option<(SystemTime, u64)> {
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }

    /// What the file was when it was read: its modification time and size. A later read that finds
    /// another is a change to judge; one that finds the same is the file already judged.
    pub fn stamp(&self) -> Option<(SystemTime, u64)> {
        self.stamp
    }

    /// Where the file is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The limits it holds.
    pub fn limits(&self) -> &LimitsFile {
        &self.limits
    }

    /// Reads the file again when its modification time or size changed since it was read; `true`
    /// when it did, and the caller judges what it holds like a new revision. A file that changed
    /// and no longer reads is an error and leaves the limits as they were.
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read).
    pub fn reload_if_changed(&mut self) -> Result<bool, PolicyError> {
        if Self::stamp_of(&self.path) == self.stamp {
            return Ok(false);
        }
        *self = Self::read(&self.path)?;
        Ok(true)
    }
}

/// The three layers.
#[derive(Debug, Clone)]
pub struct PolicyLayers {
    install: Install,
    system: Option<LimitsFile>,
    record: PoliciesRecord,
}

type Rules = BTreeMap<String, BTreeMap<String, PolicyRule>>;

/// The sections the application names, besides the families: the bootstrap files, Outer Office's
/// settings, the facts a Station computes and the plugin scan.
const FIXED_SECTIONS: [&str; 5] = ["bootstrap", "unex_bootstrap", "oo", "facts", "plugin_scan"];

/// Whether `section` is one a rule may be written at: a family (`station`), one record of it
/// (`operation:G`), one Station's copy of that (`operation:G@alpha`), a fixed section, or a
/// provider's own (`provider:agent/claude`).
fn names_a_section(section: &str) -> bool {
    if FIXED_SECTIONS.contains(&section) {
        return true;
    }
    if let Some(provider) = section.strip_prefix("provider:") {
        return provider
            .split_once('/')
            .is_some_and(|(kind, id)| !kind.is_empty() && !id.is_empty());
    }
    let family = section.split([':', '@']).next().unwrap_or_default();
    ConfigRecord::from_name(family).is_some_and(|record| record != ConfigRecord::Policies)
}

/// Which description and builder type backs `section`: `provider:<kind>/<id>` keeps its full
/// identifier; any family section strips `:key` and `@station`.
fn section_key(section: &str) -> &str {
    let without_station = section.split('@').next().unwrap_or_default();
    if without_station.starts_with("provider:") {
        without_station
    } else {
        without_station.split(':').next().unwrap_or_default()
    }
}

/// `section` and every section that is merged beneath it when a record is judged: for
/// `family:key@station` its own name, `family:key` and `family`; for `family:key` and
/// `family@station` its own name and `family`; any other section only itself.
fn covering_sections(section: &str) -> Vec<String> {
    let mut covering = vec![section.to_owned()];
    if section.starts_with("provider:") {
        return covering;
    }
    let (name, station) = match section.split_once('@') {
        Some((name, station)) => (name, Some(station)),
        None => (section, None),
    };
    let family = name.split(':').next().unwrap_or_default();
    if name != family && station.is_some() {
        covering.push(name.to_owned());
    }
    if section != family {
        covering.push(family.to_owned());
    }
    covering
}

/// The sections AI6 describes: a family's stored record is read whole, as it would run, and
/// judged through the description of its type. A section not listed here is accepted by name in a
/// policy and judged by nothing yet.
macro_rules! described_sections {
    (
        direct: { $($(#[$meta:meta])* $name:literal => $ty:ty),* $(,)? }
        custom: { $($cname:literal => $cty:ty => $reader:expr),* $(,)? }
    ) => {
        /// The description of the type the stored record of `family` is read as, where there is one.
        fn description_of(family: &str) -> Option<coqui_builder::Description> {
            match family {
                $($(#[$meta])* $name => Some(<$ty as Describe>::description()),)*
                $($cname => Some(<$cty as Describe>::description()),)*
                _ => None,
            }
        }

        /// `profile` bound to the type of `family`; `None` when AI6 describes no such type.
        fn bind_family(family: &str, profile: &Profile) -> Option<Result<(), String>> {
            match family {
                $($(#[$meta])* $name => Some(
                    profile.bind::<$ty>().map_err(|error| error.to_string()),
                ),)*
                $($cname => Some(
                    profile.bind::<$cty>().map_err(|error| error.to_string()),
                ),)*
                _ => None,
            }
        }

        /// The record `value` of `family` (keyed by `key`) read with its defaults, as it would
        /// run, and written back as a value that holds every key; `None` when AI6 describes no
        /// such type.
        fn read_whole(
            family: &str,
            key: &str,
            value: &Value,
        ) -> Option<Result<(coqui_builder::Description, Value), String>> {
            match family {
                $($cname => Some($reader(key, value)),)*
                $($(#[$meta])* $name => Some(whole::<$ty>(value)),)*
                _ => None,
            }
        }
    };
}

described_sections! {
    direct: {
        "station" => StationRuntime,
        "unex" => UnexRecord,
        "registry" => RegistryRecord,
        "roster" => RosterSettings,
        "cables" => views::CableKeys,
        "assistant" => views::AssistantKeys,
        "compartment" => views::CompartmentKeys,
        "review" => views::ReviewKeys,
        "bootstrap" => views::BootstrapKeys,
        "unex_bootstrap" => views::UnexBootstrapKeys,
        "plugin_scan" => views::PluginScanKeys,
        "provider:agent/acp" => views::AcpSettingsKeys,
        "provider:agent/codex" => views::CodexSettingsKeys,
        "facts" => facts::StationFacts,
        #[cfg(feature = "station-tls")]
        "tls" => coqui_peer_tls::Policy,
    }
    custom: {
        "operation" => views::OperationKeys => |_key, value| read_operation_keys(value),
        "pool" => views::PoolKeys => read_pool_keys,
        "theater" => views::TheaterKeys => read_theater_keys,
        "provider:agent/antigravity" => views::AntigravitySettingsKeys => |_key, value| read_antigravity_keys(value),
        "provider:agent/claude" => views::ClaudeSettingsKeys => |_key, value| read_claude_keys(value),
    }
}

fn describe_built<T>(built: T) -> Result<(coqui_builder::Description, Value), String>
where
    T: Describe + coqui_builder::Inspect,
{
    let written = guatiao_builder::to_value(&built).map_err(|error| error.to_string())?;
    Ok((T::description(), written))
}

fn read_operation_keys(value: &Value) -> Result<(coqui_builder::Description, Value), String> {
    let built = crate::directorates::m::roster::operation_policy_keys(value)?;
    describe_built(built)
}

fn read_pool_keys(key: &str, value: &Value) -> Result<(coqui_builder::Description, Value), String> {
    let built = crate::directorates::q::pool_policy_keys(key, value)?;
    describe_built(built)
}

fn read_theater_keys(
    key: &str,
    value: &Value,
) -> Result<(coqui_builder::Description, Value), String> {
    let theater = crate::directorates::m::theaters::Theaters::from_record_value(key, value)
        .map_err(|error| error.to_string())?;
    describe_built(views::TheaterKeys::of(&theater))
}

fn read_antigravity_keys(value: &Value) -> Result<(coqui_builder::Description, Value), String> {
    let built = views::AntigravitySettingsKeys::from_value(value)?;
    describe_built(built)
}

fn read_claude_keys(value: &Value) -> Result<(coqui_builder::Description, Value), String> {
    let built = views::ClaudeSettingsKeys::from_value(value)?;
    describe_built(built)
}

/// `value` read as a `T` with its defaults filled in and written back with every key it
/// describes: a key the value lacks is missing to a [`ValueView`].
fn whole<T>(value: &Value) -> Result<(coqui_builder::Description, Value), String>
where
    T: Describe + coqui_builder::Inspect,
{
    let built: T = guatiao_builder::from_value(value).map_err(|error| error.to_string())?;
    describe_built(built)
}

/// `profile` bound to the type of `section`, where there is one.
fn bind(section: &str, profile: &Profile) -> Result<(), String> {
    let family = section_key(section);
    let Some(description) = description_of(family) else {
        return Ok(());
    };
    for (path, _) in profile.entries() {
        if !description.knows(path.segments()) {
            return Err(format!("{path} is no key of the section"));
        }
    }
    bind_family(family, profile).unwrap_or(Ok(()))
}

/// A rule and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    note: Option<String>,
    layer: LayerName,
}

/// One section of the effective policy.
#[derive(Debug, Clone, Default)]
pub struct Section {
    profile: Profile,
    held: BTreeMap<String, Held>,
    /// Keys a rule of kind `any` dropped, for a more specific section to drop from a wider one.
    cleared: BTreeSet<String>,
}

impl Section {
    /// The rules, as coqui-builder's profile.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// The note of the rule at `key`.
    pub fn note(&self, key: &str) -> Option<&str> {
        self.held.get(key)?.note.as_deref()
    }

    /// The layer the rule at `key` came from.
    pub fn layer(&self, key: &str) -> Option<LayerName> {
        self.held.get(key).map(|held| held.layer)
    }

    fn lay(
        &mut self,
        at: &str,
        section: &str,
        rules: &BTreeMap<String, PolicyRule>,
        layer: LayerName,
    ) -> Result<(), PolicyError> {
        for (key, rule) in rules {
            let path: KeyPath =
                key.parse()
                    .map_err(|error: coqui_builder::PathError| PolicyError::Rule {
                        at: format!("{at}.{section}.{key:?}"),
                        reason: error.to_string(),
                    })?;
            let text = path.to_string();
            let built = rule.to_rule().map_err(|reason| PolicyError::Rule {
                at: format!("{at}.{section}.{key:?}"),
                reason,
            })?;
            if matches!(built.expect(), Expect::Any) {
                self.profile.remove(&path);
                self.held.remove(&text);
                self.cleared.insert(text);
            } else {
                self.profile.insert(path, built);
                self.cleared.remove(&text);
                self.held.insert(
                    text,
                    Held {
                        note: rule.note.clone(),
                        layer,
                    },
                );
            }
        }
        Ok(())
    }

    /// This section with `later` laid over it, the later winning per key.
    fn over(mut self, later: &Section) -> Section {
        for text in &later.cleared {
            if let Ok(path) = text.parse::<KeyPath>() {
                self.profile.remove(&path);
            }
            self.held.remove(text);
        }
        for (path, rule) in later.profile.entries() {
            self.profile.insert(path.clone(), rule.clone());
        }
        self.held.retain(|key, _| {
            later
                .profile
                .entries()
                .iter()
                .all(|(path, _)| path.to_string() != *key)
        });
        self.held.extend(
            later
                .held
                .iter()
                .map(|(key, held)| (key.clone(), held.clone())),
        );
        self
    }
}

impl PolicyLayers {
    /// The shipped install, no system file and no record: a fresh install.
    ///
    /// # Errors
    ///
    /// As [`Install::shipped`].
    pub fn fresh() -> Result<Self, PolicyError> {
        Self::new(Install::shipped()?.clone(), None, PoliciesRecord::default())
    }

    /// The layers, checked: the system file and the record are refused when they do not hold
    /// together (see [`check_record`](Self::check_record)).
    ///
    /// # Errors
    ///
    /// The first thing that is wrong.
    pub fn new(
        install: Install,
        system: Option<LimitsFile>,
        record: PoliciesRecord,
    ) -> Result<Self, PolicyError> {
        let layers = Self {
            install,
            system,
            record: PoliciesRecord::default(),
        };
        layers.check_limits()?;
        layers.check_record(&record)?;
        Ok(Self { record, ..layers })
    }

    /// The layers for a program that judges what is stored (a Station, the gateway): as
    /// [`new`](Self::new), except that a rule of the record at a key the limits hold is not an
    /// error. It is left out of the policy and told in the second answer, one notice each, so a
    /// machine's administrator holding a key never stops a program that a person's record, written
    /// before the limit, would otherwise keep from starting. [`check_record`](Self::check_record)
    /// still refuses such a rule when a record is written.
    ///
    /// # Errors
    ///
    /// As [`new`](Self::new) for everything but a held rule.
    pub fn new_setting_aside_held(
        install: Install,
        system: Option<LimitsFile>,
        record: PoliciesRecord,
    ) -> Result<(Self, Vec<SettingsNotice>), PolicyError> {
        let base = Self {
            install,
            system,
            record: PoliciesRecord::default(),
        };
        base.check_limits()?;
        let mut kept = record;
        let mut notices = Vec::new();
        for (name, policy) in &mut kept.policy {
            for (section, keys) in &mut policy.rules {
                keys.retain(|key, _| {
                    let normal = key
                        .parse::<KeyPath>()
                        .map(|path| path.to_string())
                        .unwrap_or_else(|_| key.clone());
                    match base
                        .held_by(section, key)
                        .or_else(|| base.held_by(section, &normal))
                    {
                        Some(layer) => {
                            notices.push(
                                SettingsNotice::fallback(
                                    NoticeKind::NotApplied,
                                    format!("policies.policy.{name}.rules.{section}.{key:?}"),
                                )
                                .detail(format!("held by {} and is not applied", layer.holder())),
                            );
                            false
                        }
                        None => true,
                    }
                });
            }
        }
        base.check_record(&kept)?;
        Ok((
            Self {
                record: kept,
                ..base
            },
            notices,
        ))
    }

    /// These layers with another record.
    ///
    /// # Errors
    ///
    /// As [`check_record`](Self::check_record).
    pub fn with_record(&self, record: PoliciesRecord) -> Result<Self, PolicyError> {
        self.check_record(&record)?;
        Ok(Self {
            record,
            ..self.clone()
        })
    }

    /// These layers with another system file's limits.
    ///
    /// # Errors
    ///
    /// The first thing that is wrong in the limits, or a rule of the record at a key they now hold.
    pub fn with_system(&self, system: Option<LimitsFile>) -> Result<Self, PolicyError> {
        let layers = Self::new(self.install.clone(), system, PoliciesRecord::default())?;
        layers.check_record(&self.record)?;
        Ok(Self {
            record: self.record.clone(),
            ..layers
        })
    }

    fn check_rules(at: &str, rules: &Rules) -> Result<(), PolicyError> {
        for (section, keys) in rules {
            if !names_a_section(section) {
                return Err(PolicyError::Section {
                    at: at.to_owned(),
                    section: section.clone(),
                });
            }
            // Binding builds the description of the section's whole type: once for the section, and
            // once for each rule only to name the one that is wrong.
            let mut whole = Profile::new();
            for (key, rule) in keys {
                if let (Ok(path), Ok(built)) = (key.parse(), rule.to_rule()) {
                    whole.insert(path, built);
                }
            }
            // Fewer entries: a rule that does not read, or two spellings of one key.
            if whole.entries().len() == keys.len() && bind(section, &whole).is_ok() {
                continue;
            }
            for (key, rule) in keys {
                let path: KeyPath =
                    key.parse()
                        .map_err(|error: coqui_builder::PathError| PolicyError::Rule {
                            at: format!("{at}.{section}.{key:?}"),
                            reason: error.to_string(),
                        })?;
                let built = rule.to_rule().map_err(|reason| PolicyError::Rule {
                    at: format!("{at}.{section}.{key:?}"),
                    reason,
                })?;
                let mut profile = Profile::new();
                profile.insert(path, built);
                bind(section, &profile).map_err(|reason| PolicyError::Rule {
                    at: format!("{at}.{section}.{key:?}"),
                    reason,
                })?;
            }
        }
        Ok(())
    }

    fn check_limits(&self) -> Result<(), PolicyError> {
        /// The install last found to hold together: a program has one, and asks for each record it checks.
        static HOLDS: std::sync::Mutex<Option<Install>> = std::sync::Mutex::new(None);
        let holds = |install: &Install| {
            let held = HOLDS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            held.as_ref() == Some(install)
        };
        if !holds(&self.install) {
            for (name, policy) in &self.install.policies {
                Self::check_rules(&format!("the shipped policy {name}"), &policy.rules)?;
            }
            Self::check_rules("install limits", &self.install.limits.limits)?;
            *HOLDS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(self.install.clone());
        }
        if let Some(system) = &self.system {
            Self::check_rules("system limits", &system.limits)?;
        }
        Ok(())
    }

    /// The layer whose limits fix `key` of `section` with a refusing rule: the install first. A
    /// limit at a wider section holds the key in every section laid over it (`operation` holds it
    /// at `operation:G`, `operation:G@alpha` and `operation@alpha`), since those are merged over
    /// the wider one when a record is judged.
    fn held_by(&self, section: &str, key: &str) -> Option<LayerName> {
        let covering = covering_sections(section);
        let refuses = |rules: &Rules| {
            covering.iter().any(|wider| {
                rules
                    .get(wider)
                    .and_then(|keys| keys.get(key))
                    .is_some_and(|rule| rule.on_unmet == Some(OnUnmet::Refuse))
            })
        };
        if refuses(&self.install.limits.limits) {
            Some(LayerName::Install)
        } else if self.system.as_ref().is_some_and(|s| refuses(&s.limits)) {
            Some(LayerName::System)
        } else {
            None
        }
    }

    /// Whether `next` can be the `policies` record: its `use` and every `from` name a policy and
    /// lead nowhere in a circle, every section names something, every rule can be held by what its
    /// section's keys are, and none sits at a key a higher layer's limits fix.
    ///
    /// # Errors
    ///
    /// The first thing that is wrong, naming where it was written.
    pub fn check_record(&self, next: &PoliciesRecord) -> Result<(), PolicyError> {
        let probe = Self {
            install: self.install.clone(),
            system: self.system.clone(),
            record: next.clone(),
        };
        for (name, policy) in &next.policy {
            let at = format!("policies.policy.{name}.rules");
            Self::check_rules(&at, &policy.rules)?;
            for (section, keys) in &policy.rules {
                for key in keys.keys() {
                    let normal = key
                        .parse::<KeyPath>()
                        .map(|path| path.to_string())
                        .unwrap_or_else(|_| key.clone());
                    if let Some(layer) = probe
                        .held_by(section, key)
                        .or_else(|| probe.held_by(section, &normal))
                    {
                        return Err(PolicyError::Held {
                            at: format!("policies.policy.{name}.rules.{section}.{key:?}"),
                            layer,
                        });
                    }
                }
            }
            probe.chain(name)?;
        }
        probe.chain(&next.using).map_err(|error| match error {
            PolicyError::UnknownPolicy { name, .. } => PolicyError::UnknownPolicy {
                at: "policies.use".to_owned(),
                name,
            },
            other => other,
        })?;
        Ok(())
    }

    /// The policy `name` and every policy it derives from, the one `name` names first. A recorded
    /// policy is looked for before a shipped one; one that derives from its own name derives from
    /// the shipped policy of that name.
    fn chain(&self, name: &str) -> Result<Vec<(String, &PolicyRecord, LayerName)>, PolicyError> {
        let mut chain: Vec<(String, &PolicyRecord, LayerName)> = Vec::new();
        let mut next = Some((name.to_owned(), false));
        let mut seen: BTreeSet<(String, LayerName)> = BTreeSet::new();
        while let Some((current, shipped_only)) = next.take() {
            let found = if shipped_only {
                None
            } else {
                self.record
                    .policy
                    .get(&current)
                    .map(|policy| (policy, LayerName::Record))
            }
            .or_else(|| {
                self.install
                    .policies
                    .get(&current)
                    .map(|policy| (policy, LayerName::Install))
            });
            let Some((policy, layer)) = found else {
                return Err(PolicyError::UnknownPolicy {
                    at: match chain.last() {
                        Some((from, _, _)) => format!("policies.policy.{from}.from"),
                        None => "the policy in use".to_owned(),
                    },
                    name: current,
                });
            };
            if !seen.insert((current.clone(), layer)) {
                return Err(PolicyError::Loop { name: current });
            }
            chain.push((current.clone(), policy, layer));
            if let Some(base) = &policy.base {
                next = Some((base.clone(), *base == current && layer == LayerName::Record));
            }
        }
        Ok(chain)
    }

    /// The one policy the whole application is judged against: the policy in use over the
    /// policies it derives from, the limits' `report` rules beneath it and their `refuse` rules
    /// over it.
    ///
    /// # Errors
    ///
    /// As [`check_record`](Self::check_record).
    pub fn effective(&self) -> Result<EffectivePolicy, PolicyError> {
        let mut sections: BTreeMap<String, Section> = BTreeMap::new();
        // The rules of the limits that refuse, by the section they are written at: laid again,
        // last, over whatever a more specific section of the policy in use says of the same key.
        let mut fixed: BTreeMap<String, Section> = BTreeMap::new();
        let mut lay =
            |at: &str, rules: &Rules, layer: LayerName, only: Option<OnUnmet>, keep: bool| {
                for (section, keys) in rules {
                    let picked: BTreeMap<String, PolicyRule> = keys
                        .iter()
                        .filter(|(_, rule)| {
                            only.is_none_or(|want| rule.on_unmet.unwrap_or_default() == want)
                        })
                        .map(|(key, rule)| (key.clone(), rule.clone()))
                        .collect();
                    sections
                        .entry(section.clone())
                        .or_default()
                        .lay(at, section, &picked, layer)?;
                    if keep {
                        fixed
                            .entry(section.clone())
                            .or_default()
                            .lay(at, section, &picked, layer)?;
                    }
                }
                Ok::<(), PolicyError>(())
            };
        let system = self.system.as_ref();
        let report = Some(OnUnmet::Report);
        let refuse = Some(OnUnmet::Refuse);
        if let Some(system) = system {
            lay(
                "system limits",
                &system.limits,
                LayerName::System,
                report,
                false,
            )?;
        }
        lay(
            "install limits",
            &self.install.limits.limits,
            LayerName::Install,
            report,
            false,
        )?;
        let chain = self.chain(&self.record.using)?;
        for (name, policy, layer) in chain.iter().rev() {
            lay(
                &format!("policy {name}"),
                &policy.rules,
                *layer,
                None,
                false,
            )?;
        }
        if let Some(system) = system {
            lay(
                "system limits",
                &system.limits,
                LayerName::System,
                refuse,
                true,
            )?;
        }
        lay(
            "install limits",
            &self.install.limits.limits,
            LayerName::Install,
            refuse,
            true,
        )?;
        Ok(EffectivePolicy {
            name: self.record.using.clone(),
            sections,
            fixed,
        })
    }
}

/// The effective policy of a running program, shared by whatever checks with it and replaced as
/// the program's configuration is, so a check made long after the program started judges with the
/// policy in force then. Without a configuration it holds the shipped `default`.
#[derive(Debug, Clone)]
pub struct PolicyHandle(Arc<RwLock<Arc<EffectivePolicy>>>);

impl Default for PolicyHandle {
    fn default() -> Self {
        Self::new(Arc::new(EffectivePolicy::shipped_default().clone()))
    }
}

impl PartialEq for PolicyHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for PolicyHandle {}

impl PolicyHandle {
    /// A handle holding `policy`.
    #[must_use]
    pub fn new(policy: Arc<EffectivePolicy>) -> Self {
        Self(Arc::new(RwLock::new(policy)))
    }

    /// The policy in force now.
    #[must_use]
    pub fn get(&self) -> Arc<EffectivePolicy> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Makes `policy` the one in force, for every holder of this handle.
    pub fn set(&self, policy: Arc<EffectivePolicy>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = policy;
    }
}

#[cfg(test)]
thread_local! {
    /// The last finding the policy named `default` made on this thread for each `(section, key)`,
    /// which a test reads to say which rules a set of fixtures tripped and how each reads.
    static TRIPPED: std::cell::RefCell<BTreeMap<(String, String), SettingFinding>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
}

/// The policy the application is judged against: its name and its sections.
#[derive(Debug, Clone)]
pub struct EffectivePolicy {
    name: String,
    sections: BTreeMap<String, Section>,
    /// The refusing limits alone, by section, which [`section`](Self::section) lays last.
    fixed: BTreeMap<String, Section>,
}

impl EffectivePolicy {
    /// The name of the policy in use.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Every rule of every section with its response, note and the layer it came from, as the
    /// gateway serves the policy in force.
    #[must_use]
    pub fn view(&self) -> crate::wire::policies::EffectivePolicyView {
        use crate::wire::policies::{EffectivePolicyView, RuleLine, SectionRules};
        EffectivePolicyView {
            policy: self.name.clone(),
            sections: self
                .sections
                .iter()
                .filter(|(_, section)| !section.profile.is_empty())
                .map(|(name, section)| SectionRules {
                    section: name.clone(),
                    rules: {
                        let mut rules: Vec<RuleLine> = section
                            .profile
                            .entries()
                            .iter()
                            .map(|(path, rule)| {
                                let key = path.to_string();
                                let view = RuleView::of(rule.expect(), None);
                                RuleLine {
                                    rule: ai6_diptel::station::RuleView {
                                        expect: view.expect,
                                        value: view.value,
                                        values: view.values,
                                        rank: view.rank,
                                    },
                                    response: if rule.on_unmet() == coqui_builder::Response::Refuse
                                    {
                                        ai6_diptel::word_of(&OnUnmet::Refuse)
                                    } else {
                                        ai6_diptel::word_of(&OnUnmet::Report)
                                    },
                                    note: section.note(&key).map(str::to_owned),
                                    layer: section
                                        .layer(&key)
                                        .unwrap_or(LayerName::Install)
                                        .name()
                                        .to_owned(),
                                    key,
                                }
                            })
                            .collect();
                        rules.sort_by(|left, right| left.key.cmp(&right.key));
                        rules
                    },
                })
                .collect(),
        }
    }

    /// The names of the sections that hold rules.
    pub fn section_names(&self) -> impl Iterator<Item = &str> {
        self.sections.keys().map(String::as_str)
    }

    /// The rules for one family, one record of it, and one Station's copy of that: the family's
    /// own section, then `<family>:<key>` over it, then `<family>:<key>@<station>`; then the
    /// rules of the limits that refuse are laid again over the result, in the same order, so no
    /// more specific section of a policy takes a fixed key back.
    pub fn section(&self, family: &str, key: Option<&str>, station: Option<&str>) -> Section {
        let mut names = vec![family.to_owned()];
        if let Some(key) = key {
            let record = format!("{family}:{key}");
            if let Some(station) = station {
                names.push(record.clone());
                names.push(format!("{record}@{station}"));
            } else {
                names.push(record);
            }
        } else if let Some(station) = station {
            names.push(format!("{family}@{station}"));
        }
        let mut merged = self.sections.get(family).cloned().unwrap_or_default();
        for name in &names[1..] {
            if let Some(section) = self.sections.get(name) {
                merged = merged.over(section);
            }
        }
        for name in &names {
            if let Some(section) = self.fixed.get(name) {
                merged = merged.over(section);
            }
        }
        merged
    }

    /// `value`, read through `description` as a [`ValueView`], judged against `section`. A key
    /// the value does not hold is missing, so `value` should hold every key the Station would run.
    pub fn judge_with(
        &self,
        label: &str,
        section: &Section,
        description: &coqui_builder::Description,
        value: &Value,
    ) -> Findings {
        let mut report = Report::new(description);
        section.profile.judge(
            description,
            &ValueView::new(description, value),
            &mut report,
        );
        Findings {
            found: report
                .unmet()
                .map(|finding| self.finding(label, section, description, finding))
                .collect(),
        }
    }

    /// The stored record `value` of `family` at `key` (and, for a Station's own copy, `station`),
    /// read with its defaults as the Station would run it and judged against this policy.
    ///
    /// A family AI6 has no description of yet is not judged.
    ///
    /// # Errors
    ///
    /// A sentence when the record does not read.
    pub fn judge_record(
        &self,
        family: ConfigRecord,
        key: &str,
        station: Option<&str>,
        value: &Value,
    ) -> Result<Findings, String> {
        let section = self.section(family.name(), Some(key), station);
        if section.profile.is_empty() {
            return Ok(Findings::default());
        }
        let label = if family.is_singleton() {
            family.name().to_owned()
        } else {
            format!("{}:{key}", family.name())
        };
        // The record read with its defaults, as it would run, and written back as a value that
        // holds every key.
        match read_whole(family.name(), key, value) {
            Some(read) => {
                let (description, whole) = read?;
                Ok(self.judge_with(&label, &section, &description, &whole))
            }
            None => Ok(Findings::default()),
        }
    }

    /// Any fixed or described section (`bootstrap`, `unex_bootstrap`, `plugin_scan`, `facts`, ...)
    /// judged against this policy.
    ///
    /// # Errors
    ///
    /// A sentence when the subject does not serialize.
    pub fn judge_section<T>(&self, section_name: &str, subject: &T) -> Result<Findings, String>
    where
        T: Describe + coqui_builder::Inspect,
    {
        self.judge_keyed(section_name, None, None, section_name, subject)
    }

    /// Evaluates `subject` against the section resolved for `(family, key, station)` and labels
    /// any finding with `label`.
    pub(crate) fn judge_keyed<T>(
        &self,
        family: &str,
        key: Option<&str>,
        station: Option<&str>,
        label: &str,
        subject: &T,
    ) -> Result<Findings, String>
    where
        T: Describe + coqui_builder::Inspect,
    {
        let section = self.section(family, key, station);
        if section.profile.is_empty() {
            return Ok(Findings::default());
        }
        let value = guatiao_builder::to_value(subject).map_err(|error| error.to_string())?;
        Ok(self.judge_with(label, &section, &T::description(), &value))
    }

    /// Judges all described configuration records and Agent `handler_settings` in `snapshot` for
    /// `station`.
    ///
    /// When `effective_theaters` is supplied (merging code-defined `extra_theaters`), it is judged
    /// instead of `snapshot.settings.theaters`.
    ///
    /// # Errors
    ///
    /// A sentence when a section fails to serialize or read against its schema.
    pub fn judge_snapshot(
        &self,
        snapshot: &ConfigSnapshot,
        station: Option<&str>,
        effective_theaters: Option<&Theaters>,
    ) -> Result<Findings, String> {
        let mut found = Vec::new();
        let mut extend = |findings: Findings| found.extend(findings.found);

        extend(self.judge_keyed(
            "station",
            None,
            station,
            "station",
            &snapshot.settings.station,
        )?);
        extend(self.judge_keyed("unex", None, station, "unex", &snapshot.settings.unex)?);
        extend(self.judge_keyed(
            "registry",
            None,
            station,
            "registry",
            &snapshot.settings.registry,
        )?);
        extend(self.judge_keyed(
            "roster",
            None,
            station,
            "roster",
            snapshot.roster.settings(),
        )?);
        extend(self.judge_keyed(
            "cables",
            None,
            station,
            "cables",
            &views::CableKeys::of(&snapshot.settings.cables),
        )?);
        extend(self.judge_keyed(
            "assistant",
            None,
            station,
            "assistant",
            &views::AssistantKeys::of(snapshot.roster.assistant()),
        )?);
        #[cfg(feature = "station-tls")]
        {
            let tls = snapshot.settings.tls.clone().unwrap_or_default();
            extend(self.judge_keyed("tls", None, station, "tls", &tls)?);
        }
        for compartment in snapshot.settings.compartments.iter() {
            let label = format!("compartment:{}", compartment.id);
            extend(self.judge_keyed(
                "compartment",
                Some(&compartment.id),
                station,
                &label,
                &views::CompartmentKeys::of(compartment),
            )?);
        }
        for (name, review) in snapshot.roster.reviews() {
            let label = format!("review:{name}");
            extend(self.judge_keyed(
                "review",
                Some(name),
                station,
                &label,
                &views::ReviewKeys::of(review),
            )?);
        }
        for pool in snapshot.settings.loadouts.pools() {
            let label = format!("pool:{}", pool.id());
            extend(self.judge_keyed(
                "pool",
                Some(pool.id()),
                station,
                &label,
                &views::PoolKeys::of(pool),
            )?);
        }
        let theaters = effective_theaters.unwrap_or(&snapshot.settings.theaters);
        for theater in theaters.reachable() {
            let label = format!("theater:{}", theater.id);
            extend(self.judge_keyed(
                "theater",
                Some(&theater.id),
                station,
                &label,
                &views::TheaterKeys::of(&theater),
            )?);
        }
        for operation in snapshot.roster.operations() {
            let label = format!("operation:{}", operation.id);
            extend(
                self.judge_keyed(
                    "operation",
                    Some(&operation.id),
                    station,
                    &label,
                    &views::OperationKeys::of(operation).with_charge(
                        snapshot
                            .roster
                            .charges()
                            .get(&format!("operation:{}", operation.id)),
                    ),
                )?,
            );
        }
        // The Agent keeping an Operation's charge, judged against this policy with the system
        // file's limits, which the roster's own check, made as it is read, does not have.
        let mut elsewhere = BTreeMap::<String, Vec<String>>::new();
        for charge in snapshot.roster.charges().values() {
            if charge.scope.operation().is_none() {
                continue;
            }
            let Ok(keeper) = snapshot.roster.agent(None, &charge.settings.agent) else {
                continue;
            };
            let mut facts = facts::StationFacts::default();
            facts.charge.keeper_clearance = keeper.clearance.clone();
            if keeper.clearance == "00" && keeper.posted_only_to.is_none() {
                elsewhere
                    .entry(keeper.id.clone())
                    .or_default()
                    .push(charge.scope.to_string());
            }
            if let Some(finding) = self.judge_moment("charge.keeper_clearance", &facts) {
                extend(Findings {
                    found: vec![finding],
                });
            }
        }
        // One finding: an Agent may keep several charges, and is narrowed once.
        let mut facts = facts::StationFacts::default();
        facts.charge.keeper_holds_elsewhere = elsewhere
            .iter()
            .map(|(keeper, scopes)| format!("{keeper} (keeps {})", scopes.join(", ")))
            .collect();
        if let Some(finding) = self.judge_moment("charge.keeper_holds_elsewhere", &facts) {
            extend(Findings {
                found: vec![finding],
            });
        }
        let providers = snapshot.settings.station.limits().providers;
        for id in snapshot.roster.agent_ids() {
            let Ok(agent) = snapshot.roster.agent(None, id) else {
                continue;
            };
            for route in agent.route_list() {
                let on_route = agent.on_route(&route);
                extend(self.judge_route(
                    &route.handler,
                    &route.handler_settings,
                    &on_route.env,
                    providers.get(&route.handler),
                )?);
            }
        }
        Ok(Findings { found })
    }

    /// An Agent route's `handler_settings` judged against `provider:agent/<handler>`.
    ///
    /// A handler AI6 describes no settings of is judged by what its settings hold, each key as the
    /// kind of value it is: a rule at a key they do not hold judges nothing.
    ///
    /// # Errors
    ///
    /// A sentence when the settings do not read.
    pub fn judge_handler_settings(&self, handler: &str, value: &Value) -> Result<Findings, String> {
        let label = format!("provider:agent/{handler}");
        let section = self.section(&label, None, None);
        if section.profile.is_empty() {
            return Ok(Findings::default());
        }
        match read_whole(&label, handler, value) {
            Some(read) => {
                let (description, whole) = read?;
                Ok(self.judge_with(&label, &section, &description, &whole))
            }
            None => {
                let (description, whole) = views::described_by_value(value);
                let mut findings = self.judge_with(&label, &section, &description, &whole);
                findings.found.retain(|finding| {
                    !matches!(finding.reason.as_str(), "missing" | "unknown_key")
                });
                Ok(findings)
            }
        }
    }

    /// One route of an Agent as its Runs would build the handler: the route's `handler_settings`
    /// laid over the Station's `[providers.<id>]` table (`defaults`), and the environment of the
    /// Run, judged against `provider:agent/<handler>`. A route with no settings of its own is
    /// judged only for what its environment says (Codex's tool check) and for Codex's own setting.
    ///
    /// # Errors
    ///
    /// A sentence when the settings do not read.
    pub fn judge_route(
        &self,
        handler: &str,
        settings: &crate::provider_settings::ChosenSettings,
        env: &BTreeMap<String, String>,
        defaults: Option<&crate::provider_settings::ChosenSettings>,
    ) -> Result<Findings, String> {
        let read = |value: &Value| {
            BTreeMap::<String, Value>::from_value(value).map_err(|error| error.to_string())
        };
        let subject = if handler == "codex" {
            // The tool check is the Run's environment; `escalation_under_sandbox` and `limit_kinds`
            // are settings.
            let mut table = match defaults {
                Some(defaults) => read(defaults.value())?,
                None => BTreeMap::new(),
            };
            if !settings.is_empty() {
                table.extend(read(settings.value())?);
            }
            if !env.contains_key(views::CODEX_TOOL_CHECK_ENV)
                && !table.contains_key("escalation_under_sandbox")
                && !table.contains_key("limit_kinds")
            {
                return Ok(Findings::default());
            }
            views::CodexSettingsKeys::of_settings(env, &table)?
                .to_value()
                .map_err(|error| error.to_string())?
        } else {
            if settings.is_empty() {
                return Ok(Findings::default());
            }
            let mut table = match defaults {
                Some(defaults) => read(defaults.value())?,
                None => BTreeMap::new(),
            };
            table.extend(read(settings.value())?);
            table.to_value().map_err(|error| error.to_string())?
        };
        self.judge_handler_settings(handler, &subject)
    }

    /// Judges a resolved account pool against its `pool:<id>` policy section.
    ///
    /// # Errors
    ///
    /// A sentence when the pool keys fail to serialize.
    pub fn judge_pool(
        &self,
        pool: &crate::directorates::q::AccountPool,
        station: Option<&str>,
    ) -> Result<Findings, String> {
        let label = format!("pool:{}", pool.id());
        self.judge_keyed(
            "pool",
            Some(pool.id()),
            station,
            &label,
            &views::PoolKeys::of(pool),
        )
    }

    /// The Station's bootstrap file keys judged against the `bootstrap` section.
    ///
    /// # Errors
    ///
    /// A sentence when the keys do not serialize.
    pub fn judge_bootstrap(&self, bootstrap: &views::BootstrapKeys) -> Result<Findings, String> {
        self.judge_section("bootstrap", bootstrap)
    }

    /// The gateway's bootstrap file keys judged against the `unex_bootstrap` section.
    ///
    /// # Errors
    ///
    /// A sentence when the keys do not serialize.
    pub fn judge_unex_bootstrap(
        &self,
        bootstrap: &views::UnexBootstrapKeys,
    ) -> Result<Findings, String> {
        self.judge_section("unex_bootstrap", bootstrap)
    }

    /// A plugin scan item judged against the `plugin_scan` section.
    ///
    /// # Errors
    ///
    /// A sentence when the item does not serialize.
    pub fn judge_plugin_scan(&self, scan: &views::PluginScanKeys) -> Result<Findings, String> {
        self.judge_section("plugin_scan", scan)
    }

    /// The shipped `default` policy with no system file and default `policies` record.
    #[must_use]
    pub fn shipped_default() -> &'static Self {
        static SHIPPED_DEFAULT_POLICY: OnceLock<EffectivePolicy> = OnceLock::new();
        SHIPPED_DEFAULT_POLICY.get_or_init(|| {
            PolicyLayers::fresh()
                .expect("shipped install policy parses")
                .effective()
                .expect("shipped default policy compiles")
        })
    }

    /// The standing facts of a Station judged against the `facts` section.
    ///
    /// # Errors
    ///
    /// A sentence when the facts do not write as a value.
    pub fn judge_facts(&self, facts: &facts::StationFacts) -> Result<Findings, String> {
        self.judge_section("facts", facts)
    }

    /// Judges stored records of `record` (the family as it would be stored, at `station`'s own
    /// scope when it names one) against this effective policy.
    ///
    /// # Errors
    ///
    /// A sentence naming the family when a record does not read as one: a record judged is read
    /// the way the Station that follows it would read it.
    pub fn judge_stored_records(
        &self,
        record: crate::directorates::m::config::ConfigRecord,
        station: Option<&str>,
        records: &[(String, crate::directorates::m::config::StoredRecord)],
    ) -> Result<Findings, String> {
        use crate::directorates::m::config::{
            ConfigRecord, StationRuntime, UnexRecord, cable_config,
        };
        let mut out = Findings::default();
        let first = records.first().map(|(_, definition)| definition);
        let named = |reason: String| format!("{}: {reason}", record.name());
        match record {
            ConfigRecord::Cables => {
                if let Some(definition) = first {
                    let cables = cable_config(definition).map_err(named)?;
                    out.found.extend(
                        self.judge_keyed(
                            "cables",
                            None,
                            station,
                            "cables",
                            &views::CableKeys::of(&cables),
                        )?
                        .found,
                    );
                }
            }
            ConfigRecord::Plugin => {
                // Each library is judged by itself and labelled with its file, so a library added
                // beside one already stored is a finding of its own that a person confirms.
                #[cfg(feature = "daemon")]
                for (key, definition) in records {
                    let pins = crate::directorates::m::config::pin_set(std::iter::once((
                        key.clone(),
                        definition.clone(),
                    )))
                    .map_err(named)?;
                    let scan = crate::station::plugins::PluginPolicy::new(Some(pins)).scan_keys();
                    out.found.extend(
                        self.judge_keyed(
                            "plugin_scan",
                            None,
                            station,
                            &format!("plugin_scan:{key}"),
                            &scan,
                        )?
                        .found,
                    );
                }
            }
            ConfigRecord::Unex => {
                if let Some(definition) = first {
                    let unex = definition.read::<UnexRecord>().map_err(named)?;
                    out.found.extend(
                        self.judge_keyed("unex", None, station, "unex", &unex)?
                            .found,
                    );
                    let facts = facts::StationFacts::default().with_unex(&unex);
                    out.found.extend(self.judge_facts(&facts)?.found);
                }
            }
            ConfigRecord::Station => {
                if let Some(definition) = first {
                    let runtime = definition.read::<StationRuntime>().map_err(named)?;
                    out.found.extend(
                        self.judge_keyed("station", None, station, "station", &runtime)?
                            .found,
                    );
                }
            }
            #[cfg(feature = "station-tls")]
            ConfigRecord::Tls => {
                use crate::directorates::m::config::TlsPolicy;
                if let Some(definition) = first {
                    let policy = definition.read::<TlsPolicy>().map_err(named)?.into_inner();
                    out.found.extend(
                        self.judge_keyed("tls", None, station, "tls", &policy)?
                            .found,
                    );
                }
            }
            ConfigRecord::Pool => {
                for (key, definition) in records {
                    let keys = crate::directorates::q::pool_policy_keys(key, definition.value())
                        .map_err(named)?;
                    out.found.extend(
                        self.judge_keyed(
                            "pool",
                            Some(key),
                            station,
                            &format!("pool:{key}"),
                            &keys,
                        )?
                        .found,
                    );
                    // The accounts that send a credential over plain `http` beyond this machine.
                    let facts = facts::StationFacts {
                        pools: crate::directorates::q::pool_account_facts(key, definition.value())
                            .map_err(named)?,
                        ..facts::StationFacts::default()
                    };
                    out.found.extend(
                        self.judge_facts(&facts)?
                            .found
                            .into_iter()
                            .filter(|finding| finding.key.starts_with("pools.")),
                    );
                }
            }
            ConfigRecord::Agent => {
                out.found.extend(
                    self.judge_stored_agents(records, &BTreeMap::new())
                        .map_err(named)?
                        .found,
                );
            }
            ConfigRecord::Review => {
                for (key, definition) in records {
                    out.found.extend(
                        self.judge_record(ConfigRecord::Review, key, station, definition.value())?
                            .found,
                    );
                }
            }
            ConfigRecord::Compartment => {
                for (key, definition) in records {
                    let compartment =
                        crate::directorates::m::compartments::Compartment::from_definition(
                            key.clone(),
                            definition,
                        )
                        .map_err(|error| named(error.to_string()))?;
                    out.found
                        .extend(self.judge_compartment_record(&compartment)?.found);
                }
            }
            _ => {}
        }
        Ok(out)
    }

    /// The routes of stored Agent records judged as their Runs would build the handler: laid over
    /// `providers`, the Station's `[providers.<id>]` tables.
    ///
    /// # Errors
    ///
    /// A sentence when a record does not read as an Agent or its settings do not read.
    pub fn judge_stored_agents(
        &self,
        records: &[(String, crate::directorates::m::config::StoredRecord)],
        providers: &BTreeMap<String, crate::provider_settings::ChosenSettings>,
    ) -> Result<Findings, String> {
        let mut out = Findings::default();
        for (_, definition) in records {
            for route in crate::directorates::m::roster::stored_agent_routes(definition)? {
                out.found.extend(
                    self.judge_route(
                        &route.handler,
                        &route.settings,
                        &route.env,
                        providers.get(&route.handler),
                    )?
                    .found,
                );
            }
        }
        Ok(out)
    }

    /// The facts about the secrets the stored `secret` records give, with the stored
    /// `secret_provider` records that say where they come from, judged against this policy. Which
    /// providers read files outside the Station's own secrets directory is for the Station to say
    /// and is left out here.
    ///
    /// # Errors
    ///
    /// A sentence when the records do not read as a catalog.
    pub fn judge_secret_records(
        &self,
        secrets: &[(String, crate::directorates::m::config::StoredRecord)],
        providers: &[(String, crate::directorates::m::config::StoredRecord)],
    ) -> Result<Findings, String> {
        let facts = facts::StationFacts {
            secrets: crate::directorates::q::secret_record_facts(secrets, providers)
                .map_err(|reason| format!("secret: {reason}"))?,
            ..facts::StationFacts::default()
        };
        Ok(Findings {
            found: self
                .judge_facts(&facts)?
                .found
                .into_iter()
                .filter(|finding| {
                    finding.key.starts_with("secrets.")
                        && finding.key != "secrets.providers_outside_secrets_dir"
                })
                .collect(),
        })
    }

    /// Judges an [`AssistantSettings`](crate::directorates::m::assistant::AssistantSettings)
    /// record against the `assistant` policy section and its
    /// static `facts.assistant.*` rules.
    ///
    /// # Errors
    ///
    /// A sentence when the assistant settings fail to serialize.
    pub fn judge_assistant(
        &self,
        assistant: &crate::directorates::m::assistant::AssistantSettings,
    ) -> Result<Findings, String> {
        let mut findings = self.judge_section("assistant", &views::AssistantKeys::of(assistant))?;
        let mut facts = facts::StationFacts::default();
        facts.assistant = facts::AssistantFacts::of(assistant, false);
        findings.found.extend(
            self.judge_facts(&facts)?
                .found
                .into_iter()
                .filter(|finding| finding.key.starts_with("assistant.")),
        );
        Ok(findings)
    }

    /// Judges [`UnexLimits`](crate::directorates::m::unex_limits::UnexLimits) against the `unex`
    /// policy section.
    ///
    /// # Errors
    ///
    /// A sentence when the limits fail to serialize.
    pub fn judge_unex_limits(
        &self,
        limits: &crate::directorates::m::unex_limits::UnexLimits,
    ) -> Result<Findings, String> {
        let record = crate::directorates::m::config::UnexRecord {
            gateway: limits.gateway.clone(),
            controls: limits.controls.clone(),
            timeline: limits.timeline.clone(),
            search: limits.search.clone(),
            attach: limits.attach.clone(),
            login: limits.login.clone(),
            text: limits.text.clone(),
            pairing: limits.pairing.clone(),
            liaison: limits.liaison.clone(),
            secret_prompts: limits.secret_prompts.clone(),
            relay: limits.relay.clone(),
            moved_credentials: limits.moved_credentials.clone(),
            account_sign_ins: limits.account_sign_ins.clone(),
            negotiate: limits.negotiate.clone(),
            ..Default::default()
        };
        self.judge_section("unex", &record)
    }

    #[cfg_attr(not(any(test, feature = "daemon")), allow(dead_code))]
    pub(crate) fn judge_operation(&self, keys: &views::OperationKeys) -> Result<Findings, String> {
        self.judge_section("operation", keys)
    }

    /// Whether this policy accepts the Operation's setting `key` as `keys` has it. A setting that
    /// cannot be judged is not accepted: the Station does not act on a choice it cannot compare
    /// with the profile the person chose.
    #[cfg_attr(not(any(test, feature = "daemon")), allow(dead_code))]
    pub(crate) fn accepts_operation(&self, keys: &views::OperationKeys, key: &str) -> bool {
        self.judge_operation(keys)
            .is_ok_and(|findings| findings.found.iter().all(|found| found.key != key))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn judge_compartment(
        &self,
        keys: &views::CompartmentKeys,
    ) -> Result<Findings, String> {
        self.judge_section("compartment", keys)
    }

    /// Judges a [`Compartment`](crate::directorates::m::compartments::Compartment) against its
    /// `compartment:<id>` policy section.
    ///
    /// # Errors
    ///
    /// A sentence when the compartment keys fail to serialize.
    pub fn judge_compartment_record(
        &self,
        compartment: &crate::directorates::m::compartments::Compartment,
    ) -> Result<Findings, String> {
        let label = format!("compartment:{}", compartment.id);
        self.judge_keyed(
            "compartment",
            Some(&compartment.id),
            None,
            &label,
            &views::CompartmentKeys::of(compartment),
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn judge_review(&self, keys: &views::ReviewKeys) -> Result<Findings, String> {
        self.judge_section("review", keys)
    }

    fn judge_moment(&self, key: &str, facts: &facts::StationFacts) -> Option<SettingFinding> {
        self.judge_facts(facts)
            .ok()?
            .found
            .into_iter()
            .find(|finding| finding.key == key)
    }

    /// Moment check: Moneypenny placed beside local Missions (`facts.assistant.beside_local_missions`).
    #[must_use]
    pub fn judge_beside_local_missions(&self, beside: bool) -> Option<SettingFinding> {
        if !beside {
            return None;
        }
        let mut facts = facts::StationFacts::default();
        facts.assistant.beside_local_missions = true;
        self.judge_moment("assistant.beside_local_missions", &facts)
    }

    /// Moment check: a conversation with Moneypenny on a handler whose own settings declare no limit on the
    /// tools its agent offers its model (`facts.assistant.without_tool_limit`). `entry` names the
    /// Agent and what its settings lack. The shipped `default` reports it; a profile that refuses
    /// it makes the answer an error.
    ///
    /// # Errors
    ///
    /// The refusal line naming policy, layer, and rule when unmet with `refuse`.
    pub fn judge_assistant_tool_limit(
        &self,
        entry: &str,
    ) -> Result<Option<SettingFinding>, String> {
        let mut facts = facts::StationFacts::default();
        facts.assistant.without_tool_limit = vec![entry.to_owned()];
        match self.judge_moment("assistant.without_tool_limit", &facts) {
            Some(finding) if finding.response == OnUnmet::Refuse => Err(finding.refusal_line()),
            other => Ok(other),
        }
    }

    /// Moment check: clearance of the Agent keeping an Operation's charge (`facts.charge.keeper_clearance`).
    ///
    /// # Errors
    ///
    /// The refusal line naming policy, layer, and rule when unmet with `refuse`.
    pub fn judge_charge_keeper(
        &self,
        scope: &str,
        agent: &str,
        clearance: &str,
    ) -> Result<Option<SettingFinding>, String> {
        let mut facts = facts::StationFacts::default();
        facts.charge.keeper_clearance = clearance.to_owned();
        match self.judge_moment("charge.keeper_clearance", &facts) {
            Some(finding) if finding.response == OnUnmet::Refuse => Err(format!(
                "charge {scope:?}: its Agent {agent:?}: {}",
                finding.refusal_line()
            )),
            other => Ok(other),
        }
    }

    /// Whether the effective policy accepts the Station taking up `what` by itself when a Mission
    /// enters `verifying` (`facts.charge.verifies`): `probe-on-entry`, `derived-deliverables`,
    /// `claims` or `unowned`. A profile that asks for a person in each case answers no, and the
    /// Station then does only what it did before.
    #[must_use]
    pub fn accepts_verification(&self, what: &str) -> bool {
        let mut facts = facts::StationFacts::default();
        facts.charge.verifies = vec![what.to_owned()];
        self.judge_moment("charge.verifies", &facts).is_none()
    }

    /// Moment check: a runner of another build than this Station's own, on the same wire
    /// (`facts.runner.other_build`). `what` names the runner and the Station's build. The shipped
    /// `default` reports it; a profile that refuses it makes the answer an error.
    ///
    /// # Errors
    ///
    /// The refusal line naming policy, layer, and rule when unmet with `refuse`.
    pub fn judge_runner_build(&self, what: &str) -> Result<Option<SettingFinding>, String> {
        let mut facts = facts::StationFacts::default();
        facts.runner.other_build = vec![what.to_owned()];
        match self.judge_moment("runner.other_build", &facts) {
            Some(finding) if finding.response == OnUnmet::Refuse => Err(finding.refusal_line()),
            other => Ok(other),
        }
    }

    /// Moment check: a handler whose provider was built before it could be asked whether it holds
    /// a Run to a clearance (`facts.handler.clearance_unknown`); `what` names the handler and the
    /// clearance. The shipped `default` refuses it; a profile may report or accept it.
    ///
    /// # Errors
    ///
    /// The refusal line naming policy, layer, and rule when unmet with `refuse`.
    pub fn judge_unknown_clearance(&self, what: &str) -> Result<Option<SettingFinding>, String> {
        let mut facts = facts::StationFacts::default();
        facts.handler.clearance_unknown = vec![what.to_owned()];
        match self.judge_moment("handler.clearance_unknown", &facts) {
            Some(finding) if finding.response == OnUnmet::Refuse => Err(finding.refusal_line()),
            other => Ok(other),
        }
    }

    /// Moment check: a Run of a route that names no account and holds no credential of its own
    /// (`facts.route.ambient_login`). `login` names the Agent's route and the login file its
    /// harness reads on the host. The shipped `default` reports it; a profile that refuses it
    /// makes the answer an error.
    ///
    /// # Errors
    ///
    /// The refusal line naming policy, layer, and rule when unmet with `refuse`.
    pub fn judge_route_ambient_login(&self, login: &str) -> Result<Option<SettingFinding>, String> {
        let mut facts = facts::StationFacts::default();
        facts.route.ambient_login = vec![login.to_owned()];
        match self.judge_moment("route.ambient_login", &facts) {
            Some(finding) if finding.response == OnUnmet::Refuse => Err(finding.refusal_line()),
            other => Ok(other),
        }
    }

    /// Moment check: whether a Source, account or sign-in URL embeds a login (`facts.address.has_login`).
    ///
    /// # Errors
    ///
    /// The refusal line naming policy, layer, and rule when unmet with `refuse`.
    pub fn judge_address_login(&self, url: &str) -> Result<Option<SettingFinding>, String> {
        if !facts::url_has_login(url) {
            return Ok(None);
        }
        let mut facts = facts::StationFacts::default();
        facts.address.has_login = true;
        match self.judge_moment("address.has_login", &facts) {
            Some(finding) if finding.response == OnUnmet::Refuse => Err(finding.refusal_line()),
            other => Ok(other),
        }
    }

    /// Moment check: whether a certificate that is outside its dates (`in_dates` false) is refused
    /// (`facts.peer.certificate_in_dates`). Nothing else of a peer is judged.
    ///
    /// # Errors
    ///
    /// The refusal line naming policy, layer, and rule when unmet with `refuse`.
    pub fn judge_certificate_dates(
        &self,
        in_dates: bool,
    ) -> Result<Option<SettingFinding>, String> {
        let mut facts = facts::StationFacts::default();
        facts.peer.certificate_in_dates = in_dates;
        match self.judge_moment("peer.certificate_in_dates", &facts) {
            Some(finding) if finding.response == OnUnmet::Refuse => Err(finding.refusal_line()),
            other => Ok(other),
        }
    }

    /// Moment check: peer pin digest algorithm and certificate date validity (`facts.peer.*`).
    ///
    /// # Errors
    ///
    /// The first refusal line naming policy, layer, and rule when unmet with `refuse`.
    pub fn judge_peer(
        &self,
        pin_digest: &str,
        certificate_in_dates: bool,
    ) -> Result<Vec<SettingFinding>, String> {
        let mut facts = facts::StationFacts::default();
        facts.peer = facts::PeerFacts {
            pin_digest: pin_digest.to_owned(),
            certificate_in_dates,
        };
        let found = self.judge_facts(&facts)?;
        let mut reports = Vec::new();
        for finding in found.found {
            if finding.key == "peer.pin_digest" || finding.key == "peer.certificate_in_dates" {
                if finding.response == OnUnmet::Refuse {
                    return Err(finding.refusal_line());
                }
                reports.push(finding);
            }
        }
        Ok(reports)
    }

    /// Moment check: what a grant to a Station's Bohío node lets its subject do that reaches
    /// beyond reading (`facts.grant.reaches`). A grant is judged where it is written, by the
    /// policy in force; what the policy reports comes back as findings, and what it refuses as
    /// the refusal line.
    ///
    /// # Errors
    ///
    /// The refusal line naming policy, layer, and rule when unmet with `refuse`.
    pub fn judge_node_grant(&self, allow: &[String]) -> Result<Vec<SettingFinding>, String> {
        let mut facts = facts::StationFacts::default();
        facts.grant = facts::GrantFacts::of(allow);
        let mut reports = Vec::new();
        for finding in self.judge_facts(&facts)?.found {
            if finding.key == "grant.reaches" {
                if finding.response == OnUnmet::Refuse {
                    return Err(finding.refusal_line());
                }
                reports.push(finding);
            }
        }
        Ok(reports)
    }

    /// What the profile in force asks for a repair of a Station's host that does `verb`
    /// (`facts.repair.unattended`, `facts.repair.permitted`): taken, held for a person's
    /// decision, or refused.
    ///
    /// # Errors
    ///
    /// A sentence when the facts do not write as a value.
    pub fn judge_station_repair(&self, verb: &str) -> Result<RepairWay, String> {
        let mut facts = facts::StationFacts::default();
        facts.repair = facts::RepairFacts::of(verb);
        self.way_of(&facts, "repair")
    }

    /// What the profile in force asks for an act of a Station's own charge on its host or a Theater
    /// it manages that does `verb` (`facts.host.unattended`, `facts.host.permitted`): taken, held
    /// for a person's decision, or refused.
    ///
    /// # Errors
    ///
    /// A sentence when the facts do not write as a value.
    pub fn judge_station_host(&self, verb: &str) -> Result<RepairWay, String> {
        let mut facts = facts::StationFacts::default();
        facts.host = facts::HostFacts::of(verb);
        self.way_of(&facts, "host")
    }

    /// The way `facts` go under the `unattended` and `permitted` rules of `section`.
    fn way_of(&self, facts: &facts::StationFacts, section: &str) -> Result<RepairWay, String> {
        let findings = self.judge_facts(facts)?;
        let (permitted, unattended) = (
            format!("{section}.permitted"),
            format!("{section}.unattended"),
        );
        let mut decide = None;
        for finding in findings.found {
            if finding.key == permitted && finding.response == OnUnmet::Refuse {
                return Ok(RepairWay::Refuse(finding.refusal_line()));
            }
            if finding.key == unattended {
                decide = Some(finding);
            }
        }
        Ok(decide.map_or(RepairWay::Take, |finding| {
            RepairWay::Decide(Box::new(finding))
        }))
    }

    fn finding(
        &self,
        label: &str,
        section: &Section,
        description: &coqui_builder::Description,
        found: &Finding,
    ) -> SettingFinding {
        let key = found.key().to_string();
        let rank = description
            .resolve(found.key().segments())
            .and_then(|resolved| resolved.description().notes().rank);
        let finding = SettingFinding {
            policy: self.name.clone(),
            layer: section
                .layer(&key)
                .unwrap_or(LayerName::Install)
                .name()
                .to_owned(),
            section: label.to_owned(),
            value: found.value().to_string(),
            written: written(found.value(), &key),
            rule: RuleView::of(found.expected(), rank),
            note: section.note(&key).map(str::to_owned),
            reason: reason_name(found.reason()),
            response: if found.response() == coqui_builder::Response::Refuse {
                OnUnmet::Refuse
            } else {
                OnUnmet::Report
            },
            key,
        };
        #[cfg(test)]
        if self.name == DEFAULT_POLICY {
            TRIPPED.with(|made| {
                made.borrow_mut().insert(
                    (section_key(label).to_owned(), finding.key.clone()),
                    finding.clone(),
                );
            });
        }
        finding
    }
}

/// What the profile in force asks of a repair of a Station's host.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum RepairWay {
    /// The profile lists the verb as one that runs without a person.
    Take,
    /// The verb waits for a person's decision; the finding is the rule that asked for it.
    Decide(Box<SettingFinding>),
    /// The profile does not allow the verb; the line names the policy, layer and rule.
    Refuse(String),
}

/// `shown` as a person writes it at `key`: no type name, a unit on a bare count of bytes or time,
/// and `***` for a secret.
fn written(shown: &coqui_builder::Shown, key: &str) -> String {
    use coqui_builder::{Datum, Shown};
    let leaf = key.rsplit('.').next().unwrap_or(key);
    let one = |datum: &Datum| {
        if datum.is_sensitive() {
            return "***".to_owned();
        }
        let text = datum.text();
        if text.is_empty() {
            return "\"\"".to_owned();
        }
        // A type that writes its own unit (`30s`) does not parse as a number.
        let unit = match () {
            () if text.parse::<f64>().is_err() => "",
            () if leaf.ends_with("bytes") => " bytes",
            () if leaf.ends_with("_seconds") || leaf.ends_with("_secs") => " s",
            () if leaf.ends_with("_ms") => " ms",
            () => "",
        };
        format!("{text}{unit}")
    };
    match shown {
        Shown::Unset => "not set".to_owned(),
        Shown::One(datum) => one(datum),
        Shown::Items(items) => {
            format!("[{}]", items.iter().map(one).collect::<Vec<_>>().join(", "))
        }
        Shown::Fields(fields) => {
            let fields: Vec<String> = fields
                .iter()
                .map(|(name, datum)| format!("{name}: {}", one(datum)))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
    }
}

fn reason_name(reason: Option<&Reason>) -> String {
    match reason {
        Some(Reason::Differs) => "differs",
        Some(Reason::Missing) => "missing",
        Some(Reason::Present) => "present",
        Some(Reason::Below) => "below",
        Some(Reason::Above) => "above",
        Some(Reason::NotOneOf) => "not_one_of",
        Some(Reason::BelowRank) => "below_rank",
        Some(Reason::AboveRank) => "above_rank",
        Some(Reason::NotSubset) => "not_subset",
        Some(Reason::ArmNotAllowed) => "arm_not_allowed",
        Some(Reason::UnknownKey) => "unknown_key",
        Some(Reason::NoOrdering) => "no_ordering",
        Some(Reason::NotApplied) => "not_applied",
        Some(Reason::Custom(_)) => "custom",
        Some(_) | None => "other",
    }
    .to_owned()
}

/// A rule as the policy writes it, for a finding to carry.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleView {
    /// `equal`, `at_least`, ...
    pub expect: String,
    /// The text `equal`, `at_least` and `at_most` compare with, and `within`'s ends as `min..max`.
    pub value: Option<String>,
    /// The texts of a list rule.
    pub values: Vec<String>,
    /// Which way the setting's values rank, for `at_least` and `at_most` of a finding:
    /// `ascending` or `descending`.
    pub rank: Option<String>,
}

impl RuleView {
    fn of(expect: &Expect, rank: Option<coqui_builder::describe::Rank>) -> Self {
        let (name, value, values): (&str, Option<String>, Vec<String>) = match expect {
            Expect::Equal(value) => ("equal", Some(value.clone()), Vec::new()),
            Expect::Within { min, max } => (
                "within",
                Some(format!(
                    "{}..{}",
                    min.as_deref().unwrap_or(""),
                    max.as_deref().unwrap_or("")
                )),
                Vec::new(),
            ),
            Expect::OneOf(values) => ("one_of", None, values.clone()),
            Expect::AtLeast(value) => ("at_least", Some(value.clone()), Vec::new()),
            Expect::AtMost(value) => ("at_most", Some(value.clone()), Vec::new()),
            Expect::SubsetOf(values) => ("subset_of", None, values.clone()),
            Expect::ItemsEqual(values) => ("items_equal", None, values.clone()),
            Expect::Required => ("required", None, Vec::new()),
            Expect::Absent => ("absent", None, Vec::new()),
            Expect::Arms(values) => ("arms", None, values.clone()),
            _ => ("any", None, Vec::new()),
        };
        let rank = matches!(expect, Expect::AtLeast(_) | Expect::AtMost(_))
            .then_some(rank)
            .flatten()
            .map(|rank| match rank {
                coqui_builder::describe::Rank::Ascending => "ascending".to_owned(),
                _ => "descending".to_owned(),
            });
        Self {
            rank,
            expect: name.to_owned(),
            value,
            values,
        }
    }
}

/// One setting outside the policy: where, the value, the rule, its note, which policy and layer,
/// and whether it is reported or refused.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingFinding {
    /// The policy in use.
    pub policy: String,
    /// The layer the rule came from: `install`, `system` or `record`.
    pub layer: String,
    /// The section: `station`, `operation:G`, ...
    pub section: String,
    /// The key in the section.
    pub key: String,
    /// The value, with its type: `Seconds(48h)`; a secret is `Type(***)`.
    pub value: String,
    /// The value as a person writes it, which the sentences show: `true`, `[a, b]`,
    /// `1024 bytes`, `***`.
    pub written: String,
    /// The rule it is outside of.
    pub rule: RuleView,
    /// The rule's note.
    pub note: Option<String>,
    /// Why, as coqui-builder names it: `below_rank`, `differs`, ...
    pub reason: String,
    /// What the rule asks for.
    pub response: OnUnmet,
}

impl SettingFinding {
    /// The finding as a sentence, built from the data and never parsed back.
    pub fn line(&self) -> String {
        self.to_wire().line()
    }

    /// Refusal sentence naming the policy, layer, section, key and rule.
    pub fn refusal_line(&self) -> String {
        self.to_wire().refusal_line()
    }

    /// Converts this finding into its DipTel wire representation.
    #[must_use]
    pub fn to_wire(&self) -> ai6_diptel::station::SettingFinding {
        ai6_diptel::station::SettingFinding {
            policy: self.policy.clone(),
            layer: self.layer.clone(),
            section: self.section.clone(),
            key: self.key.clone(),
            value: self.value.clone(),
            written: self.written.clone(),
            rule: ai6_diptel::station::RuleView {
                expect: self.rule.expect.clone(),
                value: self.rule.value.clone(),
                values: self.rule.values.clone(),
                rank: self.rule.rank.clone(),
            },
            note: self.note.clone(),
            reason: self.reason.clone(),
            response: ai6_diptel::word_of(&self.response),
        }
    }
}

/// What judging a subject found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Findings {
    /// Every setting outside the policy.
    pub found: Vec<SettingFinding>,
}

impl Findings {
    /// Builds the DipTel `CheckIn.settings` payload for `policy` with `notices`.
    #[must_use]
    pub fn to_wire(
        &self,
        policy: &str,
        notices: Vec<SettingsNotice>,
    ) -> ai6_diptel::station::SettingsStatus {
        ai6_diptel::station::SettingsStatus {
            policy: policy.to_owned(),
            findings: self.found.iter().map(SettingFinding::to_wire).collect(),
            notices,
        }
    }
    /// The findings whose rule refuses.
    pub fn refused(&self) -> impl Iterator<Item = &SettingFinding> {
        self.found
            .iter()
            .filter(|finding| finding.response == OnUnmet::Refuse)
    }

    /// Whether nothing is outside the policy.
    pub fn is_empty(&self) -> bool {
        self.found.is_empty()
    }

    /// Number of findings.
    pub fn len(&self) -> usize {
        self.found.len()
    }

    /// Iterates over the findings in order.
    pub fn iter(&self) -> std::slice::Iter<'_, SettingFinding> {
        self.found.iter()
    }

    /// The `(section, key)` of each finding, in order.
    pub fn places(&self) -> Vec<(&str, &str)> {
        self.found
            .iter()
            .map(|finding| (finding.section.as_str(), finding.key.as_str()))
            .collect()
    }
}

impl IntoIterator for Findings {
    type Item = SettingFinding;
    type IntoIter = std::vec::IntoIter<SettingFinding>;

    fn into_iter(self) -> Self::IntoIter {
        self.found.into_iter()
    }
}

impl<'a> IntoIterator for &'a Findings {
    type Item = &'a SettingFinding;
    type IntoIter = std::slice::Iter<'a, SettingFinding>;

    fn into_iter(self) -> Self::IntoIter {
        self.found.iter()
    }
}

impl std::ops::Index<usize> for Findings {
    type Output = SettingFinding;

    fn index(&self, index: usize) -> &Self::Output {
        &self.found[index]
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod producers;

pub use facts::{SealingFacts, StationFacts};
#[cfg(any(test, feature = "daemon"))]
pub(crate) use views::OperationKeys;
#[cfg(test)]
pub(crate) use views::ReviewKeys;
pub use views::{
    BootstrapKeys, PluginScanBundleLimits, PluginScanKeys, SecretRefKind, SqlTls, UnexBootstrapKeys,
};

pub(crate) mod views;

pub mod check;

pub mod facts;

#[cfg(test)]
mod facts_tests;

#[cfg(test)]
mod vocabulary_tests {
    use super::*;
    use ai6_diptel::{from_word, word_of};

    #[test]
    fn on_unmet_vocabulary() {
        for (variant, word) in [(OnUnmet::Report, "report"), (OnUnmet::Refuse, "refuse")] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<OnUnmet>(word), Some(variant));
        }
        assert_eq!(from_word::<OnUnmet>("unknown-word"), None);
    }
}
