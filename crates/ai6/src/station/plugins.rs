//! Guatiao provider discovery and construction for the daemon.

#[cfg(test)]
pub(crate) mod account_testing;
mod bohio_sources;
mod sources;
pub use sources::BundleLimits;
#[cfg(test)]
mod sources_tests;

use core::fmt;
use std::collections::{BTreeMap, BTreeSet};
use std::env::consts::DLL_EXTENSION;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ai6_api::account::{Ai6AccountProvider, NativeAccountProvider};
use ai6_api::source::SourceSlot;
use coqui_access_kit::{CacheOptions, Cached};
use coqui_acp_api::AccountProvider;
use coqui_peer::PeerId;
use coqui_peer::storage::{Access, Folder, Storage as _};
use guatiao::library::{
    Checked, Declared, Instance, InstantiateError, Kind, KindMismatch, LoadError, LoadReport,
    Order, Placement, ProviderError, Registry, Role, SearchPath, Skipped, Verify, bundle_binary,
    probe, scan_path_with,
};
use guatiao::schema::read::{Kind as SchemaKind, SchemaRef};
use guatiao::{FromValue as _, Status, ToValue as _, Value};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair as _, UnparsedPublicKey};
use rustls_pki_types::PrivatePkcs8KeyDer;
use rustls_pki_types::pem::PemObject as _;
use serde::Serialize;
use sha2::Digest as _;

use crate::bootstrap::SecretRef;
use crate::directorates::m::config::{ConfigRecord, PinOrigin};
use crate::directorates::m::policies::views::PluginScanKeys;
use crate::directorates::m::policies::{PolicyHandle, SettingFinding};
use crate::directorates::m::provider_secrets::{SecretBearing, Zeroizing, resolve_named};
#[cfg(test)]
use crate::directorates::registry::bona_fides::library_pin;
use crate::directorates::registry::bona_fides::{
    LibraryPin, PinCheck, PinSet, PluginProfile, PublisherKey, publisher_message,
};
use crate::provider_settings::ChosenSettings;
use crate::providers::{
    ACCOUNT_PROVIDER_KIND, AI6_ACCOUNT_PROVIDER_KIND, BOHIO_SOURCE_KIND, FoundLibrary,
    GUACARA_KIND, ProviderEntry, SignInEntry, lacks_an_address,
};
use crate::station::settings_status::{NoticeKind, SettingsNotice};

use crate::directorates::m::access::{
    Accounts, Authenticator, Authorizer, Directory, KIND_PREFIX, Negotiator, SignInPolicy,
};
use crate::directorates::q::ephemeral::TheaterProvider;
#[cfg(feature = "host-node")]
use crate::directorates::q::host::bohio::BohioReach;
#[cfg(feature = "host-providers")]
use crate::directorates::q::host::ssh::SshReach;
use crate::directorates::q::host::{HostTransport, Reach, Sources, TheaterEnvironment};
use crate::directorates::q::outbound::SecretSet;
use crate::directorates::q::safehouse::SafeHouseProvider;
use crate::directorates::q::secret_kind::SecretKeeper;
use crate::directorates::q::terminal::{
    HarnessStdio, Terminal, TerminalOffer, TerminalRefusal, choose_terminal,
};
use crate::directorates::q::transport::TransportClient;
use crate::directorates::registry::sources::{Source, SourceBatch, SourceFacts, SourcePoll};
use crate::directorates::registry::tracker::Tracker;
use crate::directorates::section_00::agent::AgentHandler;
use crate::directorates::section_00::programs::HarnessSearch;
use crate::station::found_terminal::FoundTerminal;
#[cfg(feature = "host-node")]
use crate::station::node::made::{
    MadeLimits, MadeNode, Recipe, SecretReader, SourceSecrets, SourceSpec,
};
#[cfg(feature = "host-node")]
use crate::station::node::theater::StationHost;
use agentic_host::{ExecSource, FilesSource, TerminalSource};

/// A loaded provider visible to the daemon.
#[derive(Debug, Clone, Serialize)]
pub struct ProviderInfo {
    /// The provider ID configured by an Agent or Operation.
    pub id: String,
    /// A human-readable provider name.
    pub name: String,
    /// Why the provider is unavailable, if it reported a local restriction.
    pub unavailable: Option<String>,
}

/// What happened when the daemon scanned configured provider paths.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PluginScanSummary {
    /// The plugin profile the scan ran under: `strict`, `report` or `off`.
    pub profile: String,
    /// The directories and library files the scan looked in: the configured paths, or, with none,
    /// the directories searched by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scanned: Vec<String>,
    /// Guatiao libraries that loaded, by the path they were found at.
    pub loaded: Vec<String>,
    /// Candidate files skipped by the kind filter or scanner.
    pub skipped: Vec<String>,
    /// Provider libraries that failed to load.
    pub failed: Vec<String>,
    /// Plugin paths or directories the daemon could not inspect.
    pub unreadable: Vec<String>,
    /// Each AI6 provider library found, with its digest and what the pin set said.
    pub checked: Vec<LibraryCheck>,
    /// Libraries the `strict` profile did not load, and why.
    pub refused: Vec<String>,
    /// The libraries behind `refused` that a person could approve: each with its digest, the
    /// kinds it declares and who signed it, read without running it.
    pub found: Vec<FoundLibrary>,
    /// What the scan reports: that it runs with the profile off, each library that loaded
    /// unpinned or against its pin, each script account provider, a widened reach and each source
    /// setting that differs from its default.
    pub notices: Vec<SettingsNotice>,
    /// What a source file said about itself the first time it served (`isolation`, `home`), as
    /// `FILE: subject: words`: for example that the environment reaches an interpreter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// The settings each script source file declares, read from the file without running it: what
    /// a person may set for a source, and the form to ask for it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_settings: Vec<SourceSettingsEntry>,
    /// Policy-evaluable summary keys for this scan.
    #[serde(skip)]
    pub(crate) policy_keys: crate::directorates::m::policies::views::PluginScanKeys,
}

/// The settings a script source file declares (`guatiao_source_settings`), as a Station reports
/// them beside its providers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SourceSettingsEntry {
    /// The type of library the source serves (`python`, `js`, `lua`, ...).
    pub serves: String,
    /// The source file, as the scan shows it.
    pub file: String,
    /// The JSON Schema of its settings, with the registry's `import_dirs`.
    pub schema: guatiao_serde::SerdeValue,
    /// Guatiao's form over that schema; absent when the schema implies none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<guatiao_serde::SerdeValue>,
}

/// One AI6 provider library a scan found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LibraryCheck {
    /// Where it was found.
    pub path: String,
    /// Its `sha256:HEX` digest.
    pub digest: String,
    /// `accepted: pin sha256:..`, `accepted: publisher ed25519:..`, `unpinned` or
    /// `refused: <why>`.
    pub verdict: String,
}

/// What a scan builds with from the `station` record's tables, read as the Station starts: the
/// limits of the script account providers, how long the Theaters' host probes wait and the limits
/// of the nodes made for Theaters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ScanLimits {
    script_operations: u64,
    script_time: std::time::Duration,
    host_probe_wait: std::time::Duration,
    node_offers_wait: std::time::Duration,
    made: MadeLimits,
}

impl ScanLimits {
    fn of(limits: &crate::station::limits::StationLimits) -> Self {
        Self {
            script_operations: limits.accounts.script_operations,
            script_time: limits.accounts.script_time.0,
            host_probe_wait: limits.transports.host_probe_wait.0,
            node_offers_wait: limits.transports.node_offers_wait.0,
            made: MadeLimits {
                idle: limits.transports.sources_idle.0,
                opens_per_minute: limits.transports.sources_opens_per_minute,
                streams: limits.transports.sources_at_once,
                secret_wait: limits.transports.sources_secret_wait.0,
            },
        }
    }
}

impl ScanLimits {
    /// The limits of a script account provider's call, as the source takes them.
    fn script(self) -> sources::ScriptLimits {
        sources::ScriptLimits {
            operations: self.script_operations,
            time_ms: u64::try_from(self.script_time.as_millis()).unwrap_or(u64::MAX),
        }
    }
}

impl Default for ScanLimits {
    fn default() -> Self {
        Self::of(&crate::station::limits::StationLimits::default())
    }
}

/// How [`PluginPolicy::scan`] checks the provider libraries it finds.
///
/// Every library loads through Guatiao's verified load whatever the profile: each file is read
/// once, hashed, shown to this policy's check, and mapped from those same bytes. Under
/// [`PluginProfile::Strict`] the check refuses a library or source file the pin set does not
/// accept, and a source reads no file of a script library but those a pin accepted; under
/// `Report` every library loads and each one the pin set does not accept is reported; under
/// `Off` the check accepts everything. Guatiao's own allowances (`Unheld`, `ChangedDeclaration`)
/// are never given.
#[derive(Debug, Clone)]
pub struct PluginPolicy {
    profile: PluginProfile,
    pins: PinSet,
    origins: BTreeMap<String, PinOrigin>,
    source_settings: BTreeMap<String, guatiao::Map>,
    bundle_limits: BundleLimits,
    work_dir: Option<PathBuf>,
    policy: PolicyHandle,
    limits: ScanLimits,
}

impl Default for PluginPolicy {
    /// `report` with no pins: every library loads and each is listed as unpinned.
    fn default() -> Self {
        Self {
            profile: PluginProfile::Report,
            pins: PinSet::new(),
            origins: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            bundle_limits: BundleLimits::default(),
            work_dir: None,
            policy: PolicyHandle::default(),
            limits: ScanLimits::default(),
        }
    }
}

impl PluginPolicy {
    /// The policy for `pins` (`None` when the Station has no pin set). The profile is the pin
    /// set's own, else `strict` with a pin set and `report` without.
    pub fn new(pins: Option<PinSet>) -> Self {
        let profile = PluginProfile::default_for(pins.is_some());
        Self {
            profile,
            pins: pins.unwrap_or_default(),
            origins: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            bundle_limits: BundleLimits::default(),
            work_dir: None,
            policy: PolicyHandle::default(),
            limits: ScanLimits::default(),
        }
    }

    /// The policy for the pin set a command was given: `pins` when it names one, which must
    /// exist, else `default_pins`, which may be absent (no pin set: `report`). `profile`
    /// overrides the pin set's own.
    ///
    /// # Errors
    ///
    /// Returns an error when `pins` names a file that does not exist, or either file cannot
    /// be read or is not a valid pin set; the message names the file.
    pub fn load(
        pins: Option<&Path>,
        default_pins: Option<&Path>,
        profile: Option<PluginProfile>,
    ) -> std::io::Result<Self> {
        let named = |path: &Path, error: std::io::Error| {
            std::io::Error::new(error.kind(), format!("{}: {error}", path.display()))
        };
        let set = match (pins, default_pins) {
            (Some(path), _) => match PinSet::load(path) {
                Ok(Some(set)) => Some(set),
                Ok(None) => {
                    return Err(named(
                        path,
                        std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            "the named pin set does not exist",
                        ),
                    ));
                }
                Err(error) => return Err(named(path, error)),
            },
            (None, Some(path)) => PinSet::load(path).map_err(|error| named(path, error))?,
            (None, None) => None,
        };
        let mut policy = Self::builder(set);
        if let Some(profile) = profile {
            policy = policy.profile(profile);
        }
        Ok(policy.build())
    }

    /// Scans each directory or library path under this policy; see [`PluginPolicy`] for what
    /// each profile loads. A directory is not searched recursively.
    ///
    /// The registry stays mapped for the daemon lifetime because instances and runs may call
    /// code from the loaded libraries after construction.
    pub fn scan(&self, paths: &[PathBuf]) -> Plugins {
        Plugins::scan_checked(paths, self)
    }

    /// The profile scans run under.
    pub fn profile(&self) -> PluginProfile {
        self.profile
    }

    /// The accepted libraries.
    pub fn pins(&self) -> &PinSet {
        &self.pins
    }
}
/// Builds a [`PluginPolicy`]: set what differs from the defaults, then [`build`](Self::build).
#[derive(Debug, Clone)]
#[must_use]
pub struct PluginPolicyBuilder(PluginPolicy);

impl PluginPolicy {
    /// A builder over what [`PluginPolicy::new`] makes.
    pub fn builder(pins: Option<PinSet>) -> PluginPolicyBuilder {
        PluginPolicyBuilder(Self::new(pins))
    }

    /// Scans with the limits the `station` record sets for what a scan builds: the operations and time of a
    /// script account provider's call (`[accounts] script_operations`, `script_time`) and how long a Theater's
    /// host probes wait (`[transports] host_probe_wait`, `node_offers_wait`). They are read as the Station
    /// starts; without this the record's defaults apply.
    #[must_use]
    pub fn station_limits(mut self, limits: &crate::station::limits::StationLimits) -> Self {
        self.limits = ScanLimits::of(limits);
        self
    }

    /// A builder over this value, to change what it holds.
    pub fn into_builder(self) -> PluginPolicyBuilder {
        PluginPolicyBuilder(self)
    }
}

impl Default for PluginPolicyBuilder {
    /// A builder over [`PluginPolicy::default`]: `report` with no pins.
    fn default() -> Self {
        Self(PluginPolicy::default())
    }
}

impl PluginPolicyBuilder {
    /// The finished [`PluginPolicy`].
    #[must_use]
    pub fn build(self) -> PluginPolicy {
        self.0
    }

    /// Names, in a refusal, the record each pin came from.
    pub fn pin_origins(mut self, origins: BTreeMap<String, PinOrigin>) -> Self {
        self.0.origins = origins;
        self
    }

    /// Sets how much a script library may hold before it is read; every scan reports each limit
    /// raised above its default.
    pub fn bundle_limits(mut self, limits: BundleLimits) -> Self {
        self.0.bundle_limits = limits;
        self
    }

    /// Judges the libraries a scan lets load under a profile that only reports with `policy`, the
    /// effective policy of the program, which a rule that refuses can keep a library out with: a
    /// library the policy refuses is not loaded and the rest of the program starts. The handle is
    /// read at each check, so the policy replaced after a scan is the one the next check uses.
    pub fn policy_handle(mut self, policy: PolicyHandle) -> Self {
        self.0.policy = policy;
        self
    }

    /// Keeps what a scan writes for its sources (the kind descriptions, copies of a source file for
    /// another reach) under `dir`, the Station's own directory, which must be one only this
    /// account may change. Without one a scan uses a temporary directory.
    pub fn work_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.0.work_dir = Some(dir.into());
        self
    }

    /// Configures the source files of type `serves` (`python`, `js`, ...) with `settings`, the keys
    /// each file declares as its settings (`isolation`, `paths`, `home`, `limits`, ...; the scan
    /// reports them in [`PluginScanSummary::source_settings`]). A source whose settings the file's
    /// schema refuses (an unknown key, a wrong kind of value) is not served. The scan sets
    /// `manifests` and `kinds` itself: `dirs` and `manifests` given here are dropped and reported,
    /// since they would name libraries no pin covers. Every other setting given at other than the
    /// file's declared default (Python's `paths`, `home` and `isolation`, a raised limit) is passed
    /// to the source and reported in [`PluginScanSummary::notices`] under every profile, with the
    /// key as its path, the value and the default.
    pub fn source_settings(mut self, serves: impl Into<String>, settings: guatiao::Map) -> Self {
        self.0.source_settings.insert(serves.into(), settings);
        self
    }

    /// Uses `profile` whatever the pin set asks for.
    pub fn profile(mut self, profile: PluginProfile) -> Self {
        self.0.profile = profile;
        self
    }
}

/// Why a configured provider could not be constructed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PluginBuildError {
    /// No loaded provider has this ID.
    NotFound { provider: String },
    /// The provider does not implement the requested AI6 kind.
    WrongKind { provider: String },
    /// The provider reported that it cannot run in this environment.
    Unavailable { provider: String, reason: String },
    /// This provider requires an explicit configuration value.
    ConfigurationRequired { provider: String },
    /// The provider rejected its configuration.
    InvalidConfiguration { provider: String, reason: String },
    /// The provider failed while constructing an instance.
    Refused { provider: String, reason: String },
}

impl fmt::Display for PluginBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { provider } => write!(f, "no provider `{provider}` is loaded"),
            Self::WrongKind { provider } => {
                write!(f, "provider `{provider}` does not implement this AI6 kind")
            }
            Self::Unavailable { provider, reason } => {
                write!(f, "provider `{provider}` is unavailable: {reason}")
            }
            Self::ConfigurationRequired { provider } => {
                write!(f, "provider `{provider}` requires configuration")
            }
            Self::InvalidConfiguration { provider, reason } => {
                write!(
                    f,
                    "provider `{provider}` rejected its configuration: {reason}"
                )
            }
            Self::Refused { provider, reason } => {
                write!(f, "provider `{provider}` refused construction: {reason}")
            }
        }
    }
}

impl core::error::Error for PluginBuildError {}

/// What builds a test's transport from a Theater's settings.
#[cfg(test)]
pub(crate) type StandIn = Arc<
    dyn Fn(&Value) -> Result<Box<dyn crate::directorates::q::transport::Transport>, String>
        + Send
        + Sync,
>;

/// Reads the secrets a configuration record names in the settings of the provider it chose.
pub(crate) trait RecordSecrets: Send + Sync {
    /// What `reference` reads for the record `record` (its family and key), which names it.
    ///
    /// # Errors
    ///
    /// Why it cannot be read or is not that record's, never a value nor a provider's own words.
    fn read(
        &self,
        reference: &SecretRef,
        record: (ConfigRecord, &str),
    ) -> Result<Zeroizing<String>, String>;

    /// Whether the secret `name` is a credential that was typed into `record` and moved out of it.
    fn moved_out_of(&self, name: &str, record: (ConfigRecord, &str)) -> bool;
}

/// What stands for the words of who was given a secret, where they could quote it.
pub(crate) const WITHHELD: &str =
    "its settings name a secret; the reason is withheld, since it may quote the credential";

/// A record's settings as its provider is given them.
struct Given {
    config: Value,
    /// Whether a secret was read into them.
    secret: bool,
    /// The secrets that were read into them.
    read: SecretSet,
}

/// A record's `handler_settings` as a field runner is given them.
#[derive(Debug)]
pub(crate) struct RunnerSettings {
    pub(crate) settings: ChosenSettings,
    /// Whether a secret was read into them.
    secret: bool,
}

impl RunnerSettings {
    /// The settings for the runner, and what makes of its refusal the words that may be told: its own, unless they
    /// could quote a secret.
    pub(crate) fn split(self) -> (ChosenSettings, impl Fn(String) -> String) {
        let secret = self.secret;
        (self.settings, move |error| {
            if secret {
                format!("the runner refused the Run: {WITHHELD}")
            } else {
                error
            }
        })
    }
}

/// A Source whose settings hold a credential a Station read: its value is replaced in what the Source says went
/// wrong.
struct Discreet {
    source: Box<dyn Source>,
    read: SecretSet,
}

impl Discreet {
    fn told<T>(&self, answer: Result<T, ProviderError>) -> Result<T, ProviderError> {
        answer.map_err(|error| ProviderError::new(error.status, &self.read.redact(error.message())))
    }
}

impl Source for Discreet {
    // What the provider was built with, not what this type has.
    fn has_slot(&self, slot: SourceSlot) -> bool {
        self.source.has_slot(slot)
    }

    fn facts(&self) -> Result<SourceFacts, ProviderError> {
        self.told(self.source.facts())
    }

    fn poll(&self, request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        self.told(self.source.poll(request))
    }

    fn board_url(&self) -> Result<Option<String>, ProviderError> {
        self.told(self.source.board_url())
    }

    fn issue_templates(&self) -> Result<Vec<String>, ProviderError> {
        self.told(self.source.issue_templates())
    }
}

impl Given {
    /// `error` of the provider these settings went to, without its own words where they could quote a secret.
    fn told(&self, error: PluginBuildError) -> PluginBuildError {
        let withheld = || WITHHELD.to_owned();
        match error {
            PluginBuildError::InvalidConfiguration { provider, .. } if self.secret => {
                PluginBuildError::InvalidConfiguration {
                    provider,
                    reason: withheld(),
                }
            }
            PluginBuildError::Refused { provider, .. } if self.secret => {
                PluginBuildError::Refused {
                    provider,
                    reason: withheld(),
                }
            }
            error => error,
        }
    }
}

/// The process-lifetime host for loaded AgentHandler, Terminal, Transport, SafeHouseProvider,
/// Source and secret provider libraries, and the built-in secret providers.
pub struct Plugins {
    registry: ManuallyDrop<Registry>,
    /// The providers of Bohío's source kinds, lent to the node made for a Theater.
    bohio_sources: ManuallyDrop<Registry>,
    summary: PluginScanSummary,
    /// The configuration each provider is built with when its caller gives none.
    defaults: BTreeMap<String, Value>,
    /// The kind descriptions written for the sources of scripts, kept as long as they may read them.
    _kinds: Option<tempfile::TempDir>,
    /// What the `station` record sets for the host probes of the Theaters this builds.
    limits: ScanLimits,
    /// The effective policy of the program, which an address a source is built with is judged by.
    policy: PolicyHandle,
    /// How a Theater that is another Station's host finds that Station's node.
    #[cfg(feature = "host-node")]
    station_nodes: std::sync::OnceLock<Arc<dyn crate::station::node::theater::StationNodes>>,
    /// How another Station's host is asked to run a command; its Theater when none is set.
    #[cfg(feature = "host-node")]
    host_run: std::sync::OnceLock<Arc<dyn crate::station::node::host::HostRun>>,
    /// What reads the secrets the configuration's records name; none until a Station serves.
    record_secrets: SecretReader,
    /// Transports a test stands in for a provider with, by the provider ID a Theater names.
    #[cfg(test)]
    stand_ins: std::sync::Mutex<BTreeMap<String, StandIn>>,
    /// Providers a test says are scripts.
    #[cfg(test)]
    scripted: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

impl Plugins {
    /// Scans each directory or library path for AI6 handlers, access providers, terminals,
    /// transports, safe houses or sources under the default policy (`report`, no pins).
    ///
    /// The registry stays mapped for the daemon lifetime because instances and runs
    /// may call code from the loaded libraries after construction.
    pub fn scan(paths: &[PathBuf]) -> Self {
        PluginPolicy::default().scan(paths)
    }

    /// [`PluginPolicy::scan`]: every file the registry opens, a library, a source file or a file of
    /// a script library, is read once and checked by a [`Judge`] before anything of it is mapped.
    fn scan_checked(paths: &[PathBuf], policy: &PluginPolicy) -> Self {
        let mut registry = Registry::new("ai6", env!("CARGO_PKG_VERSION"));
        register_builtins(&mut registry);
        let mut summary = PluginScanSummary {
            profile: ai6_diptel::word_of(&policy.profile),
            scanned: paths
                .iter()
                .map(|path| path.display().to_string())
                .collect(),
            policy_keys: plugin_scan_keys(policy),
            ..PluginScanSummary::default()
        };
        let judge = Arc::new(
            Judge::new(policy.profile, policy.pins.clone())
                .with_origins(policy.origins.clone())
                .with_policy(policy.policy.clone()),
        );
        // Every plugin is loaded verified, whatever the profile: a Windows module answers for the
        // path it was loaded from, so a file loaded unchecked and then replaced could answer for
        // its successor.
        let mut bohio_registry = Registry::new("ai6", env!("CARGO_PKG_VERSION"));
        let checking = [&mut registry, &mut bohio_registry]
            .into_iter()
            .try_for_each(|registry| {
                let judge = Arc::clone(&judge);
                registry.set_verify(Some(Verify::new(Placement::Held, move |checked| {
                    judge.check(checked)
                })))
            });
        if let Err(unsupported) = checking {
            summary.failed.push(format!(
                "no provider library is loaded: this platform cannot hold a checked file ({unsupported})"
            ));
            return Self::unloaded(registry, summary);
        }
        if policy.profile == PluginProfile::Off {
            summary.notices.push(
                SettingsNotice::risk(
                    NoticeKind::Other("plugin_profile_off".to_owned()),
                    "station.plugins.profile",
                )
                .value("off")
                .detail("provider libraries load unchecked"),
            );
        }
        let paths = &refuse_strays(paths, policy, &mut summary);
        let mut search = SearchPath::new();
        for path in paths {
            search.push(path.clone());
        }
        let mut source_files = Vec::new();
        for candidate in candidates(paths, &mut summary) {
            let Some(serves) = sources::source_of(&candidate) else {
                continue;
            };
            // Only a source file the policy accepts is added; the registry checks its bytes again.
            if judge.admits(&candidate, &mut summary) {
                source_files.push(sources::AcceptedSource {
                    shown: candidate.display().to_string(),
                    path: candidate,
                    serves,
                });
            }
        }
        let scripts = if policy.profile == PluginProfile::Off {
            sources::unchecked(paths, &policy.bundle_limits, &mut summary)
        } else {
            sources::check_scripts(
                paths,
                &policy.pins,
                policy.profile,
                &policy.bundle_limits,
                Some(&judge),
                &mut summary,
            )
        };
        let report = scan_path_with(&mut registry, &search, Order::Ascending, declares_ai6_kind);
        let bohio_report = scan_path_with(
            &mut bohio_registry,
            &search,
            Order::Ascending,
            bohio_sources::declares_kind,
        );
        summary.absorb(judge.take());
        // What one scan leaves for the other is skipped by neither, and what both leave is said once.
        let left = |reason: &Skipped| matches!(reason, Skipped::Filtered { .. });
        summary.take(&report, |path, reason| {
            !left(reason)
                || bohio_report
                    .skipped
                    .iter()
                    .any(|(skipped, reason)| skipped == path && left(reason))
        });
        summary.take(&bohio_report, |_, reason| !left(reason));
        let kinds = if scripts.is_empty() {
            None
        } else {
            sources::describe_kinds(policy.work_dir.as_deref(), &mut summary)
        };
        if let Some((_, file)) = &kinds {
            // The descriptions are AI6's own, and what a source reads for each library.
            judge.admit_files([(
                file.clone(),
                sha2::Sha256::digest(crate::kinds::json().as_bytes()).into(),
            )]);
            sources::serve(
                &mut registry,
                &judge,
                &source_files,
                &scripts,
                &policy.source_settings,
                file,
                &mut summary,
                policy.limits.script(),
            );
        }
        summary.absorb(judge.take());
        Self {
            registry: ManuallyDrop::new(registry),
            bohio_sources: ManuallyDrop::new(bohio_registry),
            summary,
            defaults: BTreeMap::new(),
            _kinds: kinds.map(|(dir, _)| dir),
            limits: policy.limits,
            policy: policy.policy.clone(),
            #[cfg(feature = "host-node")]
            station_nodes: std::sync::OnceLock::new(),
            #[cfg(feature = "host-node")]
            host_run: std::sync::OnceLock::new(),
            record_secrets: SecretReader::default(),
            #[cfg(test)]
            stand_ins: std::sync::Mutex::default(),
            #[cfg(test)]
            scripted: std::sync::Mutex::default(),
        }
    }

    /// A host with no library of its own and `summary` to say why.
    fn unloaded(registry: Registry, summary: PluginScanSummary) -> Self {
        Self {
            registry: ManuallyDrop::new(registry),
            bohio_sources: ManuallyDrop::new(Registry::new("ai6", env!("CARGO_PKG_VERSION"))),
            summary,
            defaults: BTreeMap::new(),
            _kinds: None,
            limits: ScanLimits::default(),
            policy: PolicyHandle::default(),
            #[cfg(feature = "host-node")]
            station_nodes: std::sync::OnceLock::new(),
            #[cfg(feature = "host-node")]
            host_run: std::sync::OnceLock::new(),
            record_secrets: SecretReader::default(),
            #[cfg(test)]
            stand_ins: std::sync::Mutex::default(),
            #[cfg(test)]
            scripted: std::sync::Mutex::default(),
        }
    }

    /// Builds provider `<id>` with `configs[<id>]` when its caller gives no configuration of
    /// its own, as the `station` record's `[providers.<id>]` tables say.
    #[must_use]
    pub fn provider_configs(mut self, configs: BTreeMap<String, ChosenSettings>) -> Self {
        self.defaults = configs
            .into_iter()
            .map(|(id, config)| (id, config.value().clone()))
            .collect();
        self
    }

    /// Reads the secrets the configuration's records name with `secrets` from now on.
    pub(crate) fn read_record_secrets(&self, secrets: Arc<dyn RecordSecrets>) {
        *self
            .record_secrets
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(secrets);
    }

    /// `settings` as `provider` is given them: each secret their record names in a field `provider`'s schema marks a
    /// secret, or under a key it does not declare whose name says a credential, is read, and one that was moved out of
    /// that record is read wherever it stands. Blocks on the secret's provider when they name one. Settings that are
    /// no record's are given as they are written.
    fn given(&self, provider: &str, settings: &ChosenSettings) -> Result<Given, String> {
        let written = settings.value();
        let (Some(record), Ok(table)) = (settings.holder(), <&guatiao::Map>::try_from(written))
        else {
            return Ok(Given {
                config: written.clone(),
                secret: false,
                read: SecretSet::default(),
            });
        };
        let secrets = self
            .record_secrets
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or("its settings name a secret, which only a running Station reads")?;
        let mut table = table
            .clone_in(guatiao::Alloc::wiping())
            .map_err(|_| "its settings cannot be held".to_owned())?;
        let values = std::cell::RefCell::new(Vec::new());
        let read = |reference: &SecretRef| {
            let value = secrets.read(reference, record)?;
            values.borrow_mut().push(value.as_str().to_owned());
            Ok(value)
        };
        SecretBearing {
            schemas: self.config_schema(provider).as_slice(),
            ..SecretBearing::default()
        }
        .resolve(&mut table, &read)
        .and_then(|()| {
            resolve_named(
                &mut table,
                &|name| secrets.moved_out_of(name, record),
                &read,
            )
        })
        .map_err(|why| format!("its setting {why}"))?;
        Ok(Given {
            config: table.into(),
            secret: true,
            read: SecretSet::new(values.into_inner(), 1),
        })
    }

    /// `handler_settings` with the secrets their Agent's record names read, for a field runner, which has no
    /// configuration to read one from.
    pub(crate) fn settings_for_runner(
        &self,
        provider: &str,
        settings: &ChosenSettings,
    ) -> Result<RunnerSettings, String> {
        let invalid = |why| format!("provider {provider:?}: handler_settings: {why}");
        if settings.holder().is_none() {
            return Ok(RunnerSettings {
                settings: settings.clone(),
                secret: false,
            });
        }
        let given = self.given(provider, settings).map_err(invalid)?;
        Ok(RunnerSettings {
            settings: ChosenSettings::from_value(&given.config)
                .map_err(|error| invalid(error.to_string()))?,
            secret: given.secret,
        })
    }

    fn build<K>(&self, provider: &str, config: Option<&Value>) -> Result<Box<K>, PluginBuildError>
    where
        K: ?Sized + Kind,
        Box<K>: From<Instance<K>>,
    {
        build::<K>(
            &self.registry,
            provider,
            config.or_else(|| self.defaults.get(provider)),
        )
    }

    /// Says, for a test, that the provider `id` is a script's.
    #[cfg(test)]
    pub(crate) fn pretend_script(&self, id: &str) {
        self.scripted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.to_owned());
    }

    #[cfg(test)]
    pub(crate) fn from_registry(mut registry: Registry) -> Self {
        register_builtins(&mut registry);
        Self {
            registry: ManuallyDrop::new(registry),
            bohio_sources: ManuallyDrop::new(Registry::new("ai6", env!("CARGO_PKG_VERSION"))),
            summary: PluginScanSummary::default(),
            defaults: BTreeMap::new(),
            _kinds: None,
            limits: ScanLimits::default(),
            policy: PolicyHandle::default(),
            #[cfg(feature = "host-node")]
            station_nodes: std::sync::OnceLock::new(),
            #[cfg(feature = "host-node")]
            host_run: std::sync::OnceLock::new(),
            record_secrets: SecretReader::default(),
            #[cfg(test)]
            stand_ins: std::sync::Mutex::default(),
            #[cfg(test)]
            scripted: std::sync::Mutex::default(),
        }
    }

    /// Every loaded provider of every kind, with the schema and form of its configuration as
    /// its library declared them. Kinds are whatever the libraries serve; nothing here lists
    /// them.
    pub fn catalog(&self) -> Vec<ProviderEntry> {
        // A script library is pinned by the digest of its bundle, a native one by its own: the
        // pin set's reading of the file, else the digest Guatiao recorded as it was loaded.
        let digests: BTreeMap<&str, &str> = self
            .summary
            .checked
            .iter()
            .map(|check| (check.path.as_str(), check.digest.as_str()))
            .collect();
        let own = self
            .registry
            .all_ranked()
            .map(|provider| (&*self.registry, provider));
        let bohio = self
            .bohio_sources
            .all_ranked()
            .map(|provider| (&*self.bohio_sources, provider));
        own.chain(bohio)
            .map(|(registry, provider)| {
                let of_bohio = std::ptr::eq(registry, &*self.bohio_sources);
                let held = |value: &Value| guatiao_serde::SerdeValue::from(value.clone());
                let schema = provider.config_schema().map(held);
                let form = guatiao_intake::provider_form(
                    provider.config_schema(),
                    provider.meta(),
                    guatiao::Alloc::rust(),
                )
                .ok()
                .flatten()
                .as_ref()
                .map(held);
                let kinds =
                    if provider.kinds().iter().any(|kind| {
                        kind == ACCOUNT_PROVIDER_KIND || kind == AI6_ACCOUNT_PROVIDER_KIND
                    }) {
                        account_kinds(self, provider.id())
                    } else {
                        Ok(Vec::new())
                    };
                let (account_kinds, unreadable) = match kinds {
                    Ok(kinds) => (kinds, None),
                    Err(why) => (Vec::new(), Some(why)),
                };
                let digest = if account_kinds.is_empty() {
                    PeerId::of(&serde_json::to_vec(&(&schema, &form)).unwrap_or_default())
                } else {
                    PeerId::of(
                        &serde_json::to_vec(&(&schema, &form, &account_kinds)).unwrap_or_default(),
                    )
                }
                .to_string();
                ProviderEntry {
                    id: provider.id().to_string(),
                    name: provider.display_name().to_string(),
                    version: provider.version().to_string(),
                    kinds: provider
                        .kinds()
                        .iter()
                        .cloned()
                        .chain(of_bohio.then(|| BOHIO_SOURCE_KIND.to_owned()))
                        .collect(),
                    library: provider
                        .from()
                        .to_str()
                        .and_then(|path| digests.get(path))
                        .map(|digest| (*digest).to_string())
                        .or_else(|| {
                            let loaded = registry.library_of(provider)?;
                            loaded.digest().ok().flatten()
                        }),
                    unavailable: provider
                        .available()
                        .err()
                        .map(str::to_string)
                        .or(unreadable)
                        .or_else(|| {
                            (!of_bohio)
                                .then(|| self.shadows_a_default(provider.id()))
                                .flatten()
                        }),
                    schema,
                    form,
                    schema_omitted: false,
                    account_kinds,
                    sign_ins: self.sign_ins(provider.id(), provider.kinds()),
                    digest,
                }
            })
            .collect()
    }

    /// The ways a person signs in through the provider `id`, which serves `kinds`.
    fn sign_ins(&self, id: &str, kinds: &[String]) -> Vec<SignInEntry> {
        let serves = |wanted: &str| kinds.iter().any(|kind| kind == wanted);
        if serves(ACCOUNT_PROVIDER_KIND) {
            crate::station::sign_in::of_provider(self, id)
        } else if serves(<dyn AgentHandler>::NAME) {
            // An agent the `acp` handler runs signs in to its own service.
            let service = if id == "acp" { "grok" } else { id };
            crate::station::sign_in::of_harness(service, self.service_found(service))
        } else {
            Vec::new()
        }
    }

    /// The sign-in `method` of `service`, an account provider's or a harness's, as the catalogue reports it; a harness
    /// `programs` names a program for is on this host.
    #[cfg(feature = "publisher")]
    pub(crate) fn sign_in(
        &self,
        service: &str,
        method: &str,
        programs: &crate::station::renewer::HarnessPrograms,
    ) -> Option<SignInEntry> {
        let harness = crate::station::renewer::Harness::named(service);
        let offered = match harness {
            Some(harness) => crate::station::sign_in::of_harness(
                service,
                programs.chosen(harness).is_some() || self.service_found(service),
            ),
            None => crate::station::sign_in::of_provider(self, service),
        };
        offered.into_iter().find(|entry| entry.id == method)
    }

    /// Whether the program of the sign-in service `service` is on this host.
    fn service_found(&self, service: &str) -> bool {
        match crate::station::renewer::Harness::named(service) {
            Some(harness) if harness.handler() != service => {
                harness.found(&HarnessSearch::own()).is_some()
            }
            _ => self.harness_found(service),
        }
    }

    /// Whether the program the handler `id` starts is on this host.
    fn harness_found(&self, id: &str) -> bool {
        self.handler(id, None)
            .ok()
            .and_then(|built| built.program().ok().flatten())
            .is_some_and(|program| {
                HarnessSearch::own()
                    .find(&program, &BTreeMap::new())
                    .is_some()
            })
    }

    /// Returns the AgentHandler providers and their reported availability.
    pub fn handlers(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn AgentHandler>::NAME)
    }

    /// The handler providers whose harness is found on this host, by provider ID: each one
    /// available here that names the program it starts (`AgentHandler::program`) and whose
    /// program [`HarnessSearch`] finds. A handler that needs
    /// configuration before it can be built, or names no program, is not one.
    pub fn harnesses_found(&self) -> Vec<String> {
        let mut found: Vec<String> = self
            .handlers()
            .into_iter()
            .filter(|handler| handler.unavailable.is_none())
            .filter(|handler| self.harness_found(&handler.id))
            .map(|handler| handler.id)
            .collect();
        found.sort();
        found.dedup();
        found
    }

    /// Returns the terminal providers and their reported availability.
    pub fn terminals(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn Terminal>::NAME)
    }

    /// Returns the safe-house providers and their reported availability.
    pub fn safehouses(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn SafeHouseProvider>::NAME)
    }

    /// Returns the transport providers, the ones that run programs, and their reported availability.
    pub fn transports(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn ExecSource>::NAME)
    }

    /// Returns the Theater providers (ephemeral Theaters) and their reported availability.
    pub fn theater_providers(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn TheaterProvider>::NAME)
    }

    /// Constructs a Theater provider from its ID and optional Guatiao config.
    pub fn theater_provider(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn TheaterProvider>, PluginBuildError> {
        self.build::<dyn TheaterProvider>(provider, config)
    }

    /// Returns the secret providers, the built-in `file` and `env` among them, and their reported availability.
    pub fn secret_providers(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, GUACARA_KIND)
    }

    /// Constructs a secret provider from its ID and optional Guatiao config; `inline` is the values written in the
    /// references themselves. One that asks another machine is refused without its address.
    pub fn secret_provider(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<SecretKeeper, PluginBuildError> {
        self.secret_instance(provider, config, false)
    }

    /// As [`secret_provider`](Self::secret_provider), of a record that says with `asks_here` that one without an address
    /// may ask the Guácara on this machine.
    pub(crate) fn secret_instance(
        &self,
        provider: &str,
        config: Option<&Value>,
        asks_here: bool,
    ) -> Result<SecretKeeper, PluginBuildError> {
        if provider == "inline" {
            return Ok(SecretKeeper::inline());
        }
        let settings = config
            .or_else(|| self.defaults.get(provider))
            .and_then(|config| guatiao::TryAsRef::<guatiao::Map>::try_as_ref(config));
        if !asks_here && let Some(reason) = lacks_an_address(self.config_schema(provider), settings)
        {
            return Err(PluginBuildError::InvalidConfiguration {
                provider: provider.to_owned(),
                reason,
            });
        }
        self.build::<dyn guacara_api::SecretProvider>(provider, config)
            .map(SecretKeeper::new)
    }

    /// Whether the provider `id` is served by a script library: its library came through a source, where a native one is
    /// loaded by the host itself. A script is handed no credential in a grant and may not take the ID of the provider AI6
    /// maps a kind to.
    pub fn is_script(&self, id: &str) -> bool {
        #[cfg(test)]
        if self
            .scripted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(id)
        {
            return true;
        }
        self.registry
            .providers_of(id)
            .any(|provider| !provider.source().is_empty())
    }

    /// Why the provider `id` may not serve accounts, when it is a script that took the ID of a provider AI6 maps an
    /// account kind to.
    fn shadows_a_default(&self, id: &str) -> Option<String> {
        (crate::directorates::q::is_default_provider(id) && self.is_script(id)).then(|| {
            format!(
                "{id} is the provider AI6 maps an account kind to, and a script may not take its ID"
            )
        })
    }

    /// Returns the account providers (`account_provider`, and `ai6_account_provider` for a script's) and their
    /// reported availability.
    pub fn account_providers(&self) -> Vec<ProviderInfo> {
        let mut found = providers(&self.registry, <dyn AccountProvider>::NAME);
        for provider in providers(&self.registry, <dyn Ai6AccountProvider>::NAME) {
            if !found.iter().any(|held| held.id == provider.id) {
                found.push(provider);
            }
        }
        found
    }

    /// Constructs an account provider from its ID and optional Guatiao config: the one that serves
    /// `ai6_account_provider` as it is, or one that serves coqui-acp's `account_provider` wrapped in
    /// [`NativeAccountProvider`], which forwards every slot and drops the host.
    ///
    /// # Errors
    ///
    /// [`PluginBuildError::NotFound`] when no loaded library offers `provider`.
    pub fn account_provider(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn Ai6AccountProvider>, PluginBuildError> {
        if let Some(reason) = self.shadows_a_default(provider) {
            return Err(PluginBuildError::Unavailable {
                provider: provider.to_owned(),
                reason,
            });
        }
        match self.build::<dyn Ai6AccountProvider>(provider, config) {
            Err(PluginBuildError::WrongKind { .. }) => self
                .build::<dyn AccountProvider>(provider, config)
                .map(|native| {
                    Box::new(NativeAccountProvider(native)) as Box<dyn Ai6AccountProvider>
                }),
            built => built,
        }
    }

    /// Whether a provider of any kind has the ID `id`.
    pub fn has_provider(&self, id: &str) -> bool {
        self.registry.providers_of(id).next().is_some()
    }

    /// The JSON Schema of provider `id`'s configuration, as its library describes it.
    pub fn config_schema(&self, id: &str) -> Option<&Value> {
        self.registry
            .providers_of(id)
            .find_map(|provider| provider.config_schema())
    }

    /// As [`config_schema`](Self::config_schema), of the provider `id` that serves `kind`, one of
    /// [`READS_SECRETS`](crate::providers::READS_SECRETS): a source of a Theater's own node may have the ID of another
    /// provider.
    pub fn config_schema_of(&self, kind: &str, id: &str) -> Option<&Value> {
        if kind != BOHIO_SOURCE_KIND {
            return self.config_schema(id);
        }
        self.bohio_sources
            .providers_of(id)
            .find_map(|provider| provider.config_schema())
    }

    /// The environment variables a Source provider reads credentials from, as its configuration
    /// schema declares them (a field whose format is `credential-variable`, with the CLI aliases
    /// after a colon): each field's default, its aliases, and, given an instance's `settings`,
    /// the variable that instance names. It needs no instance to be built, so an instance whose
    /// settings fail still contributes.
    pub fn credential_variables(
        &self,
        provider: &str,
        settings: Option<&crate::station::sources::SourceSettings>,
    ) -> Vec<String> {
        let mut names = Vec::new();
        let schema = self.config_schema(provider).and_then(SchemaRef::new);
        for field in schema.iter().flat_map(|schema| schema.fields()) {
            let key = field.key();
            let SchemaKind::Str {
                format: Some(format),
                ..
            } = field.kind()
            else {
                continue;
            };
            let Some(declared) = format.strip_prefix("credential-variable") else {
                continue;
            };
            names.extend(
                declared
                    .strip_prefix(':')
                    .into_iter()
                    .flat_map(|aliases| aliases.split(','))
                    .filter(|alias| !alias.is_empty())
                    .map(str::to_owned),
            );
            let named = match settings.and_then(|settings| settings.get(key)) {
                Some(set) => <&str>::try_from(set).ok(),
                None => field
                    .default()
                    .and_then(|default| <&str>::try_from(default).ok()),
            };
            names.extend(named.map(str::to_owned));
        }
        names
    }

    /// Returns the Source providers and their reported availability.
    pub fn sources(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn Source>::NAME)
    }

    /// Returns the Tracker providers and their reported availability.
    pub fn trackers(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn Tracker>::NAME)
    }

    /// Returns the configured credential authenticators.
    pub fn authenticators(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn Authenticator>::NAME)
    }

    /// Returns the providers that decide which methods a sign-in may use.
    pub fn sign_in_policies(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn SignInPolicy>::NAME)
    }

    /// Returns the configured identity directories.
    pub fn directories(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn Directory>::NAME)
    }

    /// Returns the configured authorization policy providers.
    pub fn authorizers(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn Authorizer>::NAME)
    }

    /// Returns the providers that manage their accounts, such as the local, key and peer ones.
    pub fn account_managers(&self) -> Vec<ProviderInfo> {
        providers(&self.registry, <dyn Accounts>::NAME)
    }

    /// Constructs an account manager from its provider ID and optional Guatiao config.
    pub fn accounts(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn Accounts>, PluginBuildError> {
        self.build::<dyn Accounts>(provider, config)
    }

    /// Constructs an AgentHandler from its provider ID and optional Guatiao config.
    pub fn handler(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn AgentHandler>, PluginBuildError> {
        self.build::<dyn AgentHandler>(provider, config)
    }

    /// Constructs an AgentHandler from its provider ID and an Agent's `handler_settings`;
    /// empty settings build it with its defaults. The settings go beside what the `station`
    /// record's `[providers.<id>]` table says, which they do not replace.
    pub fn handler_from_settings(
        &self,
        provider: &str,
        settings: &ChosenSettings,
    ) -> Result<Box<dyn AgentHandler>, PluginBuildError> {
        if settings.is_empty() {
            return self.handler(provider, None);
        }
        let invalid = |reason: String| PluginBuildError::InvalidConfiguration {
            provider: provider.to_owned(),
            reason,
        };
        if let Some(schema) = self.config_schema(provider) {
            crate::provider_settings::check_agent_settings(
                provider,
                schema,
                settings.iter().map(|(key, _)| key),
            )
            .map_err(|reason| invalid(format!("handler_settings: {reason}")))?;
        }
        let given = self
            .given(provider, settings)
            .map_err(|reason| invalid(format!("handler_settings: {reason}")))?;
        self.handler_given(provider, &given.config)
            .map_err(|error| given.told(error))
    }

    fn handler_given(
        &self,
        provider: &str,
        config: &Value,
    ) -> Result<Box<dyn AgentHandler>, PluginBuildError> {
        let invalid = |reason: String| PluginBuildError::InvalidConfiguration {
            provider: provider.to_owned(),
            reason,
        };
        self.check_settings(provider, config)
            .map_err(|reason| invalid(format!("handler_settings: {reason}")))?;
        let read = |value: &Value| {
            BTreeMap::<String, Value>::from_value(value).map_err(|error| invalid(error.to_string()))
        };
        let mut table = match self.defaults.get(provider) {
            Some(defaults) => read(defaults)?,
            None => BTreeMap::new(),
        };
        table.extend(read(config)?);
        let config = table
            .to_value()
            .map_err(|error| invalid(error.to_string()))?;
        self.handler(provider, Some(&config))
    }

    /// The available terminal providers that build with their defaults, each with whether it
    /// gives a program a terminal ([`Terminal::tty`]).
    pub fn terminal_offers(&self) -> Vec<TerminalOffer> {
        self.terminals()
            .into_iter()
            .filter(|provider| provider.unavailable.is_none())
            .filter_map(|provider| {
                let tty = self.terminal(&provider.id, None).ok()?.tty();
                Some(TerminalOffer {
                    id: provider.id,
                    tty,
                })
            })
            .collect()
    }

    /// The available handlers whose harness no available terminal provider suits, with what the
    /// harness needs: a JSON harness a provider without a terminal, any other a provider with
    /// one. A package that holds such a handler cannot run its Runs, whatever else it holds.
    pub fn handlers_without_a_terminal(&self) -> Vec<(String, HarnessStdio)> {
        let offers = self.terminal_offers();
        self.handlers()
            .into_iter()
            .filter(|handler| handler.unavailable.is_none())
            .filter_map(|handler| {
                let stdio = self.handler(&handler.id, None).ok()?.stdio().ok()?;
                let wanted = stdio == HarnessStdio::Terminal;
                let suited = offers.iter().any(|offer| offer.tty == wanted);
                (!suited).then_some((handler.id, stdio))
            })
            .collect()
    }

    /// The terminal provider for a harness that talks over `stdio`, `pinned` or chosen among
    /// [`Plugins::terminal_offers`]; see [`choose_terminal`]. A pinned provider is built and
    /// asked [`Terminal::tty`] itself, whether or not it is among the offers; one that does not
    /// build is returned for the caller's construction to report.
    ///
    /// # Errors
    ///
    /// [`TerminalRefusal`] when no available provider suits the harness, or the pinned one does
    /// not.
    pub fn choose_terminal(
        &self,
        stdio: HarnessStdio,
        pinned: Option<&str>,
    ) -> Result<String, TerminalRefusal> {
        let mut offers = self.terminal_offers();
        if let Some(pinned) = pinned {
            offers.retain(|offer| offer.id != pinned);
            if let Ok(built) = self.terminal(pinned, None) {
                offers.push(TerminalOffer {
                    id: pinned.to_owned(),
                    tty: built.tty(),
                });
            }
        }
        choose_terminal(stdio, &offers, pinned)
    }

    /// Constructs a Terminal from its provider ID and optional Guatiao config.
    pub fn terminal(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn Terminal>, PluginBuildError> {
        self.build::<dyn Terminal>(provider, config)
    }

    /// The Terminal `provider` for a harness that starts on this host: a harness its environment's
    /// `PATH` does not reach is started from where [`HarnessSearch`] finds it.
    pub fn harness_terminal(&self, provider: &str) -> Result<Box<dyn Terminal>, PluginBuildError> {
        self.terminal(provider, None)
            .map(|terminal| Box::new(FoundTerminal::new(terminal)) as Box<dyn Terminal>)
    }

    /// Constructs a SafeHouseProvider from its provider ID and optional Guatiao config.
    pub fn safehouse(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn SafeHouseProvider>, PluginBuildError> {
        self.build::<dyn SafeHouseProvider>(provider, config)
    }

    /// Builds the commands, files and terminals provider `provider` offers, each as the kind the provider declares it
    /// as; a kind it does not declare is left out. Building never contacts the host.
    ///
    /// # Errors
    ///
    /// The provider is not loaded, is unavailable, or refuses `config`.
    pub fn transport_sources(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Sources, PluginBuildError> {
        fn kind<K: ?Sized + Kind>(
            plugins: &Plugins,
            provider: &str,
            config: Option<&Value>,
        ) -> Result<Option<Arc<K>>, PluginBuildError>
        where
            Box<K>: From<Instance<K>>,
        {
            match plugins.build::<K>(provider, config) {
                Ok(source) => Ok(Some(Arc::from(source))),
                Err(PluginBuildError::WrongKind { .. }) => Ok(None),
                Err(error) => Err(error),
            }
        }
        let sources = Sources {
            provider: provider.to_owned(),
            exec: kind::<dyn ExecSource>(self, provider, config)?,
            files: kind::<dyn FilesSource>(self, provider, config)?,
            terminal: kind::<dyn TerminalSource>(self, provider, config)?,
        };
        if sources.exec.is_none() && sources.files.is_none() && sources.terminal.is_none() {
            return Err(PluginBuildError::WrongKind {
                provider: provider.to_owned(),
            });
        }
        Ok(sources)
    }

    /// Finds another Station's node through `nodes`, for the Theaters that are that Station's host.
    #[cfg(feature = "host-node")]
    #[must_use]
    pub fn station_nodes(
        self,
        nodes: Arc<dyn crate::station::node::theater::StationNodes>,
    ) -> Self {
        let _ = self.station_nodes.set(nodes);
        self
    }

    /// Runs commands on another Station's host through `run`, in place of that host's Theater.
    #[cfg(feature = "host-node")]
    pub fn set_host_run(&self, run: Arc<dyn crate::station::node::host::HostRun>) {
        let _ = self.host_run.set(run);
    }

    /// How a command is run on another Station's host: the one set, else through its Theater.
    #[cfg(feature = "host-node")]
    #[must_use]
    pub fn host_run(self: &Arc<Self>) -> Arc<dyn crate::station::node::host::HostRun> {
        self.host_run
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(crate::station::node::host::NodeRun::new(Arc::clone(self))))
    }

    /// Where `station`'s node answers and what its signed record says it runs.
    ///
    /// # Errors
    ///
    /// Why it cannot be found: no Registry, no record, a record that is not believed.
    #[cfg(feature = "host-node")]
    pub fn station_node_address(
        &self,
        station: &str,
    ) -> Result<crate::station::node::theater::NodeAddress, String> {
        self.station_nodes
            .get()
            .ok_or_else(|| {
                "this Station has no Registry to find another Station's node in".to_owned()
            })?
            .address(station)
    }

    /// The transport a repair of `station`'s host runs over: its node, dialed with this Station's
    /// repair key, which is Headquarters while this Station holds the lease. Only a repair
    /// (M's tools, a person's route) builds it; a Theater's `access = { station }` never does.
    #[cfg(feature = "host-node")]
    pub fn repair_transport(
        &self,
        id: &str,
        station: &str,
    ) -> Result<crate::directorates::q::transport::TransportClient, String> {
        let host = StationHost::new(station, Arc::clone(self.nodes()?), self.nodes()?.life());
        Ok(self.node_transport(id, host.repairing()))
    }

    #[cfg(feature = "host-node")]
    fn nodes(&self) -> Result<&Arc<dyn crate::station::node::theater::StationNodes>, String> {
        self.station_nodes.get().ok_or_else(|| {
            "this command reaches no Bohio node: only a running Station does, with the Registry its acts are audited in"
                .to_owned()
        })
    }

    /// The way to other Stations' nodes, for the address of a call to one.
    ///
    /// # Errors
    ///
    /// That this process reaches no node: only a running Station does.
    #[cfg(feature = "host-node")]
    pub(crate) fn share_nodes(
        &self,
    ) -> Result<Arc<dyn crate::station::node::theater::StationNodes>, String> {
        self.nodes().cloned()
    }

    /// Answers every Theater that names provider `id` with the transport `make` builds from its settings.
    #[cfg(test)]
    pub(crate) fn stand_in(self, id: &str, make: StandIn) -> Self {
        self.stand_ins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.to_owned(), make);
        self
    }

    /// As [`Plugins::theater_transport`], for one of `theaters`: a node's link may go through the
    /// node of another of them.
    ///
    /// # Errors
    ///
    /// As [`Plugins::theater_transport`], or why the link cannot go through the Theater it names.
    pub fn theater_transport_among(
        &self,
        theater: &crate::directorates::m::theaters::Theater,
        theaters: &crate::directorates::m::theaters::Theaters,
    ) -> Result<crate::directorates::q::transport::TransportClient, String> {
        #[cfg(feature = "host-node")]
        if theater.access.is_node() {
            let carriers = theaters
                .carriers(theater)
                .map_err(|error| error.to_string())?;
            let host = self.node_host(theater, &carriers)?;
            return Ok(self.node_transport(&theater.id, host));
        }
        #[cfg(not(feature = "host-node"))]
        let _ = theaters;
        self.theater_transport(&theater.id, &theater.access)
    }

    /// Builds the transport a Theater's access settings name: its programs, files and terminals from the provider, and
    /// the reverse forward of an ssh login. Building never contacts the host. A node reached through another Theater
    /// needs the others: [`Plugins::theater_transport_among`].
    pub fn theater_transport(
        &self,
        id: &str,
        access: &crate::directorates::m::theaters::TheaterAccess,
    ) -> Result<crate::directorates::q::transport::TransportClient, String> {
        use crate::directorates::m::theaters::TheaterAccess;
        #[cfg(feature = "host-node")]
        if access.is_node() {
            if let TheaterAccess::Node(node) = access
                && let Some(through) = &node.through
            {
                return Err(format!(
                    "Theater {id:?} is reached through Theater {through:?}, by the Station whose configuration declares both"
                ));
            }
            let theater = crate::directorates::m::theaters::Theater::new(id, access.clone());
            return Ok(self.node_transport(id, self.node_host(&theater, &[])?));
        }
        #[cfg(feature = "host-node")]
        if let TheaterAccess::Sources(sources) = access {
            return self.sources_transport(id, sources);
        }
        let (provider, settings) = access.transport().map_err(|error| error.to_string())?;
        #[cfg(test)]
        if let Some(make) = self
            .stand_ins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&provider)
            .cloned()
        {
            let config = settings.value().clone();
            return make(&config).map(TransportClient::new);
        }
        let local = matches!(access, TheaterAccess::Local);
        let given = self
            .given(&provider, &settings)
            .map_err(|why| format!("provider {provider:?}: {why}"))?;
        self.transport_over(id, &provider, (!local).then_some(&given.config))
            .map_err(|reason| {
                let refused = PluginBuildError::InvalidConfiguration {
                    provider: provider.clone(),
                    reason,
                };
                match given.told(refused) {
                    PluginBuildError::InvalidConfiguration { reason, .. } if !given.secret => {
                        reason
                    }
                    withheld => withheld.to_string(),
                }
            })
    }

    /// The transport of `provider` with `config`, for the Theater `id`; without one, this machine's own.
    fn transport_over(
        &self,
        id: &str,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<TransportClient, String> {
        if let Some(config) = config {
            self.check_settings(provider, config)?;
        }
        let local = config.is_none() || provider == "native";
        let sources = self
            .transport_sources(provider, config)
            .map_err(|error| error.to_string())?;
        let mut environment =
            TheaterEnvironment::new(id, sources, local).uname_wait(self.limits.host_probe_wait);
        let mut reach: Option<Arc<dyn Reach>> = None;
        #[cfg(feature = "host-providers")]
        if provider == "ssh"
            && let Some(config) = config
        {
            let settings = bohio_ssh::SshSettings::from_value(config)
                .map_err(|error| format!("provider {provider:?}: {error}"))?;
            let ssh = SshReach::new(&settings)
                .map_err(|error| format!("provider {provider:?}: {error}"))?;
            environment = environment.platform_probe(ssh.platform_probe());
            reach = Some(Arc::new(ssh));
        }
        Ok(TransportClient::new(Box::new(HostTransport::new(
            Arc::new(environment),
            reach,
        ))))
    }

    /// The transport of Theater `id` over a node made in this process for it, which serves `access` from the loaded
    /// providers of Bohío's kinds. Neither the node nor what it reaches is asked for anything here.
    #[cfg(feature = "host-node")]
    fn sources_transport(
        &self,
        id: &str,
        access: &crate::directorates::m::theaters::SourcesAccess,
    ) -> Result<crate::directorates::q::transport::TransportClient, String> {
        let lists = access.lists()?;
        let served = |names: &Option<Vec<String>>| names.iter().any(|names| !names.is_empty());
        let nodes = self.nodes()?;
        let made = self.made_for(id, access)?;
        let host = Arc::new(StationHost::of_sources(id, made, Arc::clone(nodes))?);
        let mut offered = Sources::from_environment("bohio", host);
        offered.exec = offered.exec.filter(|_| served(&lists.exec));
        offered.files = offered.files.filter(|_| served(&lists.fs));
        offered.terminal = offered.terminal.filter(|_| served(&lists.terminal));
        // The node names no system, so the Theater's own `uname` does; no forward is granted, so there is no way through.
        let environment =
            TheaterEnvironment::new(id, offered, false).uname_wait(self.limits.host_probe_wait);
        Ok(TransportClient::new(Box::new(HostTransport::new(
            Arc::new(environment),
            None,
        ))))
    }

    /// The node of Theater `id` that serves `access`, not made yet.
    #[cfg(feature = "host-node")]
    pub(crate) fn made_for(
        &self,
        id: &str,
        access: &crate::directorates::m::theaters::SourcesAccess,
    ) -> Result<Arc<MadeNode>, String> {
        use crate::directorates::m::provider_secrets::{is_secret, names_a_secret};
        let nodes = self.nodes()?;
        let mut secrets = SourceSecrets::new(
            id,
            Arc::clone(&self.record_secrets),
            self.limits.made.secret_wait,
        );
        let mut sources = Vec::new();
        for source in access.each() {
            let schema = self.config_schema_of(BOHIO_SOURCE_KIND, &source.provider);
            let mut settings = source.settings;
            let fields = schema.and_then(SchemaRef::new);
            for field in fields.iter().flat_map(|schema| schema.fields()) {
                let (true, Some(written)) = (is_secret(&field), settings.get(field.key())) else {
                    continue;
                };
                let reference = SecretRef::from_value(written).map_err(|_| {
                    format!(
                        "source.{}.{}: is a secret: the record names one, `{{ secret = \"<name>\" }}`, and never holds it",
                        source.name,
                        field.key()
                    )
                })?;
                let asked = secrets.stand_for(&source.name, field.key(), reference);
                settings.set(field.key(), Value::from(asked.as_str()));
            }
            // Settings that still name a secret are judged once it is read into them, by the node that is made.
            let whole = Value::from(settings.clone());
            if let Some(schema) = schema
                && !names_a_secret(&whole)
            {
                crate::provider_settings::check_settings(&source.provider, schema, &whole)
                    .map_err(|why| format!("source.{}: {why}", source.name))?;
            }
            sources.push(SourceSpec {
                name: source.name,
                provider: source.provider,
                settings,
                schema: schema.cloned(),
            });
        }
        let wanted = sources
            .iter()
            .map(|source| source.provider.clone())
            .collect();
        let lent = bohio_sources::lend(&self.bohio_sources, &wanted)?;
        let station = nodes.key_file();
        let station = crate::private_file::open_link_key(&station, cabuya::auth::Method::DEFAULT)
            .map_err(|error| format!("{}: {error}", station.display()))?;
        MadeNode::new(
            Recipe {
                sources,
                access: access.lists()?,
                secrets: Arc::new(secrets),
                lend: Box::new(move || lent.sources()),
                limits: self.limits.made,
            },
            station,
            nodes.timeout(),
        )
    }

    /// The machine of `theater`'s node, its link carried by the nodes of `carriers`, the nearest to
    /// it first.
    #[cfg(feature = "host-node")]
    fn node_host(
        &self,
        theater: &crate::directorates::m::theaters::Theater,
        carriers: &[crate::directorates::m::theaters::Theater],
    ) -> Result<StationHost, String> {
        use crate::directorates::m::theaters::TheaterAccess;
        let nodes = self.nodes()?;
        let access = match &theater.access {
            TheaterAccess::Station(station) => {
                return Ok(StationHost::new(station, Arc::clone(nodes), nodes.life()));
            }
            TheaterAccess::Node(access) => access.clone(),
            _ => return Err(format!("Theater {:?} has no node", theater.id)),
        };
        let host = StationHost::of_theater(&theater.id, access, Arc::clone(nodes), nodes.life());
        let Some((carrier, further)) = carriers.split_first() else {
            return Ok(host);
        };
        let carrying = self.node_host(carrier, further)?;
        Ok(host.carried_by(
            &carrier.id,
            BohioReach::new(Box::new(move || carrying.way())),
        ))
    }

    /// The transport of Theater `id`, the machine `host`: its node's environment, audited, with the
    /// forward its grant holds.
    #[cfg(feature = "host-node")]
    fn node_transport(
        &self,
        id: &str,
        host: StationHost,
    ) -> crate::directorates::q::transport::TransportClient {
        use crate::directorates::q::host::bohio::platform_of;
        let host = Arc::new(host);
        let sources = Sources::from_environment("bohio", host.clone());
        let describing = Arc::clone(&host);
        let environment = TheaterEnvironment::new(id, sources, false)
            .uname_wait(self.limits.host_probe_wait)
            .platform_probe(platform_of(move || {
                agentic_host::Environment::describe(&*describing).map(|info| (info.os, info.arch))
            }));
        let finding = Arc::clone(&host);
        let reach: Arc<dyn Reach> = Arc::new(
            BohioReach::new(Box::new(move || finding.way()))
                .offers_wait(self.limits.node_offers_wait),
        );
        TransportClient::new(Box::new(HostTransport::new(
            Arc::new(environment),
            Some(reach),
        )))
    }

    /// `settings` as the configuration of `provider`, once the provider's schema has accepted every
    /// key; the message names the provider and the key it refused.
    fn checked(&self, provider: &str, settings: Result<Value, String>) -> Result<Value, String> {
        let settings = settings.map_err(|reason| format!("provider {provider:?}: {reason}"))?;
        self.check_settings(provider, &settings)?;
        Ok(settings)
    }

    /// Refuses `settings` when the schema of provider `provider`'s configuration does not declare
    /// one of its keys or is not met by its value. A provider that is not loaded, or declares no
    /// schema, is not judged here.
    ///
    /// # Errors
    ///
    /// A message naming the provider and the key.
    pub fn check_settings(&self, provider: &str, settings: &Value) -> Result<(), String> {
        match self
            .registry
            .providers_of(provider)
            .find_map(|found| found.config_schema())
        {
            Some(schema) => crate::provider_settings::check_settings(provider, schema, settings),
            None => Ok(()),
        }
    }

    /// Constructs a Source from its provider ID and an Operation's settings for it.
    ///
    /// # Errors
    ///
    /// [`PluginBuildError::InvalidConfiguration`] naming the provider and the key when the
    /// provider's schema does not declare a key of `settings`.
    pub fn source_from_settings(
        &self,
        provider: &str,
        settings: &crate::station::sources::SourceSettings,
    ) -> Result<Box<dyn Source>, PluginBuildError> {
        let given = self.source_config(provider, settings)?;
        let source = self
            .source(provider, Some(&given.config))
            .map_err(|error| given.told(error))?;
        if !given.secret {
            return Ok(source);
        }
        Ok(Box::new(Discreet {
            source,
            read: given.read,
        }))
    }

    /// Constructs a Tracker from its provider ID and the same settings table the Source takes.
    ///
    /// # Errors
    ///
    /// As [`Plugins::source_from_settings`].
    pub fn tracker_from_settings(
        &self,
        provider: &str,
        settings: &crate::station::sources::SourceSettings,
    ) -> Result<Box<dyn Tracker>, PluginBuildError> {
        let given = self.source_config(provider, settings)?;
        self.tracker(provider, Some(&given.config))
            .map_err(|error| given.told(error))
    }

    fn source_config(
        &self,
        provider: &str,
        settings: &crate::station::sources::SourceSettings,
    ) -> Result<Given, PluginBuildError> {
        let invalid = |reason| PluginBuildError::InvalidConfiguration {
            provider: provider.to_owned(),
            reason,
        };
        let given = self.given(provider, settings).map_err(invalid)?;
        self.check_settings(provider, &given.config)
            .map_err(|reason| given.told(invalid(reason)))?;
        for key in ["api_url", "site"] {
            if let Some(url) = settings.get_str(key) {
                self.policy
                    .get()
                    .judge_address_login(url)
                    .map_err(invalid)?;
            }
        }
        Ok(given)
    }

    /// Constructs a Theater provider from its ID and a template's settings.
    ///
    /// # Errors
    ///
    /// As [`Plugins::source_from_settings`].
    pub fn theater_provider_from_settings(
        &self,
        provider: &str,
        settings: &crate::provider_settings::ChosenSettings,
    ) -> Result<Box<dyn TheaterProvider>, PluginBuildError> {
        let config = self
            .checked(provider, Ok(settings.value().clone()))
            .map_err(|reason| PluginBuildError::InvalidConfiguration {
                provider: provider.to_owned(),
                reason,
            })?;
        self.theater_provider(provider, Some(&config))
    }

    /// Constructs a Source from its provider ID and Guatiao config.
    pub fn source(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn Source>, PluginBuildError> {
        self.build::<dyn Source>(provider, config)
    }

    /// Constructs a Tracker from its provider ID and Guatiao config (the same settings the
    /// Source takes).
    pub fn tracker(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn Tracker>, PluginBuildError> {
        self.build::<dyn Tracker>(provider, config)
    }

    /// Constructs an Authenticator from its provider ID and optional Guatiao config.
    pub fn authenticator(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn Authenticator>, PluginBuildError> {
        self.build::<dyn Authenticator>(provider, config)
    }

    /// Constructs a Negotiator, which signs in over several round trips, from its provider ID and
    /// optional Guatiao config.
    pub fn negotiator(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn Negotiator>, PluginBuildError> {
        self.build::<dyn Negotiator>(provider, config)
    }

    /// Constructs a sign-in policy from its provider ID and optional Guatiao config.
    pub fn sign_in_policy(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn SignInPolicy>, PluginBuildError> {
        self.build::<dyn SignInPolicy>(provider, config)
    }

    /// Constructs a Directory from its provider ID and optional Guatiao config.
    pub fn directory(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn Directory>, PluginBuildError> {
        self.build::<dyn Directory>(provider, config)
    }

    /// Constructs an Authorizer from its provider ID and optional Guatiao config.
    pub fn authorizer(
        &self,
        provider: &str,
        config: Option<&Value>,
    ) -> Result<Box<dyn Authorizer>, PluginBuildError> {
        self.build::<dyn Authorizer>(provider, config)
    }

    /// Constructs a Directory, its lookups kept as `cache` says
    /// ([`CacheOptions::default`]: 5 s found, 1 s not found, 10 000 entries).
    pub fn cached_directory(
        &self,
        provider: &str,
        config: Option<&Value>,
        cache: CacheOptions,
    ) -> Result<Arc<Cached<dyn Directory>>, PluginBuildError> {
        let directory: Arc<dyn Directory> = Arc::from(self.directory(provider, config)?);
        Ok(Arc::new(Cached::new(directory, cache)))
    }

    /// Constructs an Authorizer, its decisions kept as `cache` says
    /// ([`CacheOptions::default`]: 5 s granted, 1 s denied, 10 000 entries).
    pub fn cached_authorizer(
        &self,
        provider: &str,
        config: Option<&Value>,
        cache: CacheOptions,
    ) -> Result<Arc<Cached<dyn Authorizer>>, PluginBuildError> {
        let authorizer: Arc<dyn Authorizer> = Arc::from(self.authorizer(provider, config)?);
        Ok(Arc::new(Cached::new(authorizer, cache)))
    }

    /// The effective policy this host checks the address a source or sign-in is built with by:
    /// the one its program shares through [`PluginPolicyBuilder::policy_handle`], now in force.
    pub fn effective_policy(&self) -> Arc<crate::directorates::m::policies::EffectivePolicy> {
        self.policy.get()
    }

    /// Returns the scan results for diagnosis when a provider was expected but is absent.
    pub fn scan_summary(&self) -> &PluginScanSummary {
        &self.summary
    }
}

/// Tells the operator, on standard error, what the scan refused and every way it differed
/// from `strict`.
pub fn log_scan(summary: &PluginScanSummary) {
    log_scanned(summary);
    for refused in &summary.refused {
        tracing::info!("plugin not loaded: {refused}");
    }
    for notice in &summary.notices {
        super::settings_status::log("ai6", notice.clone());
    }
}

/// Says where the scan looked, so a library that is not found is not a mystery.
fn log_scanned(summary: &PluginScanSummary) {
    if summary.scanned.is_empty() {
        tracing::info!("plugins: no directory to scan for provider libraries");
    } else {
        tracing::info!(
            "plugins: scanned {} and loaded {} provider libraries",
            summary.scanned.join(", "),
            summary.loaded.len()
        );
    }
}

pub(super) fn log_scan_details(summary: &PluginScanSummary) {
    log_scanned(summary);
    for refused in &summary.refused {
        tracing::info!("plugin not loaded: {refused}");
    }
}

impl PluginPolicy {
    /// Policy-facing keys of this plugin policy's settings.
    #[must_use]
    pub(crate) fn scan_keys(&self) -> crate::directorates::m::policies::views::PluginScanKeys {
        plugin_scan_keys(self)
    }
}

fn plugin_scan_keys(
    policy: &PluginPolicy,
) -> crate::directorates::m::policies::views::PluginScanKeys {
    use crate::directorates::m::policies::views::{PluginScanBundleLimits, PluginScanKeys};
    let pins = &policy.pins;
    PluginScanKeys {
        profile_off: policy.profile == PluginProfile::Off,
        sha1_pin: pins.libraries.iter().any(|l| {
            l.pin
                .is_some_and(|p| p.digest() == coqui_peer::Digest::Sha1)
        }),
        md5_pin: pins
            .libraries
            .iter()
            .any(|l| l.pin.is_some_and(|p| p.digest() == coqui_peer::Digest::Md5)),
        publisher_signature_only: pins.libraries.iter().any(|l| {
            l.publisher.is_some()
                && l.require == crate::directorates::registry::bona_fides::Require::Either
        }),
        reaches_other_providers: pins.libraries.iter().any(|l| !l.reach.is_empty()),
        bundle_limits: PluginScanBundleLimits {
            manifest_bytes: policy.bundle_limits.manifest_bytes,
            total_bytes: policy.bundle_limits.total_bytes,
            files: policy.bundle_limits.files,
            depth: policy.bundle_limits.depth,
            paths: policy.bundle_limits.paths,
        },
        ..PluginScanKeys::default()
    }
}

/// Registers the secret providers every program has, before any library is scanned, so a
/// library offering one of their IDs does not take it.
fn register_builtins(registry: &mut Registry) {
    if let Err(error) = registry.register_local(
        "ai6-secrets",
        crate::directorates::q::secret_kind::builtin::library,
    ) {
        tracing::error!(%error, "the built-in secret providers did not register");
    }
    #[cfg(test)]
    registry
        .register_local(
            "ai6-fake-secrets",
            crate::directorates::q::secret_kind::testing::library,
        )
        .expect("the fake secret provider registers");
    #[cfg(test)]
    registry
        .register_local("ai6-test-account-provider", account_testing::library)
        .expect("the test account provider registers");
    #[cfg(feature = "daemon")]
    register_account_providers(registry);
    #[cfg(feature = "host-providers")]
    register_host_providers(registry);
}

/// The kinds of account the account provider `id` offers, read once from `offers()` of an instance built with no
/// configuration. The kind every provider lists for the harness's own login (`harness-login`) is AI6's, not the
/// provider's, and is left out.
fn account_kinds(
    plugins: &Plugins,
    id: &str,
) -> Result<Vec<crate::providers::AccountKindEntry>, String> {
    let built = plugins
        .account_provider(id, None)
        .map_err(|error| format!("its account kinds could not be read: {error}"))?;
    let offer = built
        .offers()
        .map_err(|error| format!("its account kinds could not be read: {}", error.message()))?;
    let held = |value: &Value| guatiao_serde::SerdeValue::from(value.clone());
    Ok(offer
        .kinds
        .iter()
        .filter(|kind| kind.id != coqui_acp_api::HARNESS_LOGIN)
        .map(|kind| crate::providers::AccountKindEntry {
            id: kind.id.clone(),
            title: kind.title.clone(),
            description: kind.description.clone(),
            settings: Some(held(&kind.settings)),
            form: guatiao_intake::provider_form(Some(&kind.settings), None, guatiao::Alloc::rust())
                .ok()
                .flatten()
                .as_ref()
                .map(held),
            provides: kind.provides.clone(),
            endpoints: kind
                .endpoints
                .iter()
                .map(|endpoint| crate::providers::AccountKindEndpoint {
                    purpose: endpoint.purpose.clone(),
                    key: endpoint.key.clone(),
                    default: endpoint.default.clone(),
                })
                .collect(),
            key: kind.key,
            renews: kind.renews,
            notices: kind.notices.clone(),
            logins: offer
                .logins
                .iter()
                .filter(|login| login.produces == kind.id)
                .map(|login| crate::providers::AccountKindLogin {
                    id: login.id.clone(),
                    title: login.title.clone(),
                    inputs: Some(held(&login.inputs)),
                })
                .collect(),
        })
        .collect())
}

/// Registers the account providers of the API vendors, whose kinds are `anthropic-api-key` and `openai-api-key`
/// (`coqui-acp-anthropic`, `coqui-acp-openai`), of API gateways, whose kind is `api-gateway` (`coqui-acp-gateway`), and
/// of LiteLLM proxies and Open WebUI servers, whose kinds are `litellm` and `openwebui` (`coqui-acp-litellm`,
/// `coqui-acp-openwebui`), so a library offering one of their IDs does not take it.
#[cfg(feature = "daemon")]
fn register_account_providers(registry: &mut Registry) {
    if let Err(error) =
        registry.register_local(coqui_acp_anthropic::LIBRARY, coqui_acp_anthropic::library)
    {
        tracing::error!(%error, "the Anthropic account provider did not register");
    }
    if let Err(error) =
        registry.register_local(coqui_acp_openai::LIBRARY, coqui_acp_openai::library)
    {
        tracing::error!(%error, "the OpenAI account provider did not register");
    }
    if let Err(error) =
        registry.register_local(coqui_acp_gateway::LIBRARY, coqui_acp_gateway::library)
    {
        tracing::error!(%error, "the API gateway account provider did not register");
    }
    if let Err(error) =
        registry.register_local(coqui_acp_litellm::LIBRARY, coqui_acp_litellm::library)
    {
        tracing::error!(%error, "the LiteLLM account provider did not register");
    }
    if let Err(error) =
        registry.register_local(coqui_acp_openwebui::LIBRARY, coqui_acp_openwebui::library)
    {
        tracing::error!(%error, "the Open WebUI account provider did not register");
    }
}

/// Registers the providers a Theater's way in is made of: this machine, ssh, adb, a container, a QEMU guest and,
/// on Windows, WSL. A library that offers one of their IDs does not take it.
#[cfg(feature = "host-providers")]
fn register_host_providers(registry: &mut Registry) {
    macro_rules! register {
        ($($id:literal => $library:path),+ $(,)?) => {
            $(
                if let Err(error) = registry.register_local($id, $library) {
                    tracing::error!("the built-in provider {} did not register: {error}", $id);
                }
            )+
        };
    }
    register!(
        "agentic-host-bohio-native" => agentic_host_bohio::native::library,
        "agentic-host-bohio-ssh" => agentic_host_bohio::ssh::library,
        "agentic-host-adb" => agentic_host_adb::library,
        "agentic-host-container" => agentic_host_container::library,
        "agentic-host-qemu" => agentic_host_qemu::library,
    );
    #[cfg(windows)]
    register!("agentic-host-wsl" => agentic_host_wsl::library);
}

/// The filter a scan applies to what a library declares: one of AI6's own kinds.
fn declares_ai6_kind(declared: &Declared) -> Result<(), String> {
    if declared.kinds().any(is_ai6_kind) {
        Ok(())
    } else {
        Err("it declares no supported AI6 provider kind".to_string())
    }
}

/// Whether a library is one the Station loads: it serves one of AI6's own kinds, or a source kind of Bohío's.
fn declares_a_kind(declared: &Declared) -> Result<(), String> {
    if bohio_sources::declares_one(declared) {
        return Ok(());
    }
    declares_ai6_kind(declared)
}

/// Whether `kind` is one the Station serves.
fn is_ai6_kind(kind: &str) -> bool {
    kind.starts_with(KIND_PREFIX)
        || matches!(
            kind,
            "ai6_agent_handler"
                | "ai6_terminal"
                | "ai6_safehouse"
                | "host_exec"
                | "host_files"
                | "host_terminal"
                | "ai6_theater_provider"
                | "ai6_source"
                | "ai6_tracker"
                | "guacara_secrets"
                | "account_provider"
                | "ai6_account_provider"
        )
}

/// Whether a library written in a script may serve `kind`: one of AI6's kinds but `account_provider`, which is handed
/// an account's credential in its grant and is lent no host, so only a native library serves it. A script serves
/// `ai6_account_provider`, whose grant holds no credential and whose every call is lent a host that decides what the
/// call may reach.
fn is_script_kind(kind: &str) -> bool {
    kind != "account_provider" && is_ai6_kind(kind)
}

/// Whether the library at `path` is a source file (it declares `source=`), which the scan adds
/// as a source and does not map as a library.
fn declares_source(declared: &Declared) -> bool {
    declared.values("source").next().is_some()
}

/// The library files on `paths`, as Guatiao's scan finds them: a directory's files with the
/// platform's library extension and its bundles, in name order, and each file entry as given.
fn candidates(paths: &[PathBuf], summary: &mut PluginScanSummary) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in paths {
        let entry = bundle_binary(entry).unwrap_or_else(|| entry.clone());
        if entry.is_dir() {
            match std::fs::read_dir(&entry) {
                Ok(listing) => {
                    let mut files: Vec<PathBuf> = listing
                        .filter_map(Result::ok)
                        .map(|item| item.path())
                        .filter_map(|path| {
                            if path.is_file() {
                                path.extension()
                                    .is_some_and(|extension| {
                                        extension.eq_ignore_ascii_case(DLL_EXTENSION)
                                    })
                                    .then_some(path)
                            } else {
                                bundle_binary(&path)
                            }
                        })
                        .collect();
                    files.sort();
                    found.extend(files);
                }
                Err(error) => summary
                    .unreadable
                    .push(format!("{}: {error}", entry.display())),
            }
        } else if entry.is_file() {
            found.push(entry);
        } else {
            summary
                .unreadable
                .push(format!("{}: not found", entry.display()));
        }
    }
    found.dedup();
    found
}

/// The registry's check of every file it opens, under a plugin profile and a pin set. It runs
/// on whichever thread reads a file, two at once, so what it records is behind a lock.
///
/// A library or source file is judged by the pin set under its file name; under `strict` one the
/// pin set does not accept is refused and nothing of it is mapped, under `report` it loads and the
/// summary says so, under `off` everything is accepted and nothing is recorded. A file a source
/// reads for a script library is accepted under `strict` only when its SHA-256 is one of the files
/// of a library a pin accepted ([`Judge::admit_files`]), whatever its path says: a path is a label.
struct Judge {
    profile: PluginProfile,
    pins: PinSet,
    origins: BTreeMap<String, PinOrigin>,
    policy: PolicyHandle,
    judged: Mutex<Judged>,
}

#[derive(Default)]
struct Judged {
    /// What the check recorded of the libraries and source files it was shown.
    summary: PluginScanSummary,
    /// The SHA-256 of each file of a script library a pin accepted, and of AI6's own kind
    /// descriptions: what a source may read.
    files: BTreeSet<(PathBuf, [u8; 32])>,
    /// A copy of a source file made for libraries of another reach, with the file it was made
    /// from, which names it to the pin set.
    copies: BTreeMap<PathBuf, PathBuf>,
}

/// A path as a check compares it: absolute, without a Windows verbatim prefix, and lowercase
/// there.
fn label(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text = absolute.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    if cfg!(windows) {
        PathBuf::from(text.to_lowercase())
    } else {
        PathBuf::from(text.to_owned())
    }
}

impl Judge {
    fn new(profile: PluginProfile, pins: PinSet) -> Self {
        Self {
            profile,
            pins,
            origins: BTreeMap::new(),
            policy: PolicyHandle::default(),
            judged: Mutex::default(),
        }
    }

    /// This check naming the record each pin came from.
    fn with_origins(mut self, origins: BTreeMap<String, PinOrigin>) -> Self {
        self.origins = origins;
        self
    }

    /// This check with `policy`, the effective policy a library the profile lets load is judged
    /// by.
    fn with_policy(mut self, policy: PolicyHandle) -> Self {
        self.policy = policy;
        self
    }

    fn lock(&self) -> MutexGuard<'_, Judged> {
        self.judged.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets a source read the files whose SHA-256 are `digests`.
    fn admit_files(&self, files: impl IntoIterator<Item = (PathBuf, [u8; 32])>) {
        self.lock().files.extend(
            files
                .into_iter()
                .map(|(path, digest)| (label(&path), digest)),
        );
    }

    /// Says that `copy` is the file `from`, made for another reach, so the pin set judges it as
    /// `from`.
    fn copy_of(&self, copy: &Path, from: &Path) {
        self.lock()
            .copies
            .insert(copy.to_path_buf(), from.to_path_buf());
    }

    /// What was recorded since the last call.
    fn take(&self) -> PluginScanSummary {
        std::mem::take(&mut self.lock().summary)
    }

    /// Whether the policy accepts the library or source file at `path`, read now: a source file
    /// is added only when it does, and the registry checks the bytes it maps all the same. A file
    /// that cannot be read is in `summary.failed`.
    fn admits(&self, path: &Path, summary: &mut PluginScanSummary) -> bool {
        if self.profile == PluginProfile::Off {
            return true;
        }
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                summary.failed.push(format!("{}: {error}", path.display()));
                return false;
            }
        };
        let sha256: [u8; 32] = sha2::Sha256::digest(&bytes).into();
        judge_bytes(
            self.profile,
            &self.pins,
            &self.origins,
            &self.policy,
            &mut self.lock().summary,
            path,
            (&bytes, &sha256),
        )
        .is_ok()
    }

    /// The registry's check: `Err` refuses the file in these words and maps nothing of it.
    fn check(&self, checked: &Checked<'_>) -> Result<(), String> {
        if self.profile == PluginProfile::Off {
            return Ok(());
        }
        let mut judged = self.lock();
        if checked.role == Role::File {
            if self.profile != PluginProfile::Strict
                || judged
                    .files
                    .contains(&(label(checked.path), *checked.sha256))
            {
                return Ok(());
            }
            return Err(format!(
                "{} is no file of a library a pin accepted ({})",
                checked.path.display(),
                PeerId::from_bytes(*checked.sha256)
            ));
        }
        let named = judged
            .copies
            .get(checked.path)
            .cloned()
            .unwrap_or_else(|| checked.path.to_path_buf());
        judge_bytes(
            self.profile,
            &self.pins,
            &self.origins,
            &self.policy,
            &mut judged.summary,
            &named,
            (checked.bytes, checked.sha256),
        )
    }
}

impl PluginScanSummary {
    /// Takes what a scan did onto this summary, of the skips those that `told` says yes to.
    fn take(&mut self, report: &LoadReport, told: impl Fn(&Path, &Skipped) -> bool) {
        self.loaded.extend(
            report
                .loaded
                .iter()
                .map(|(path, _)| path.display().to_string()),
        );
        // A source file is added by itself, not mapped as a library: it is no skip.
        for (path, reason) in &report.skipped {
            let line = format!("{}: {reason:?}", path.display());
            if told(path, reason)
                && !matches!(reason, Skipped::Source { .. })
                && !self.skipped.contains(&line)
            {
                self.skipped.push(line);
            }
        }
        for (path, error) in &report.failed {
            // A library the pin set did not accept is in `refused`, with what a person needs to
            // approve it.
            if let LoadError::Refused { reason, .. } = error
                && self.refused.iter().any(|line| line.contains(reason))
            {
                continue;
            }
            self.failed.push(format!("{}: {error}", path.display()));
        }
        for (path, reason) in &report.unreadable {
            let line = format!("{}: {reason}", path.display());
            if !self.unreadable.contains(&line) {
                self.unreadable.push(line);
            }
        }
    }

    /// Takes what a check recorded onto this summary, leaving out what it already holds.
    fn absorb(&mut self, judged: PluginScanSummary) {
        for check in judged.checked {
            if !self
                .checked
                .iter()
                .any(|held| held.path == check.path && held.digest == check.digest)
            {
                self.checked.push(check);
            }
        }
        for found in judged.found {
            if !self
                .found
                .iter()
                .any(|held| held.file == found.file && held.digest == found.digest)
            {
                self.found.push(found);
            }
        }
        self.policy_keys.absorb(&judged.policy_keys);
        for (into, from) in [
            (&mut self.refused, judged.refused),
            (&mut self.failed, judged.failed),
        ] {
            for line in from {
                if !into.contains(&line) {
                    into.push(line);
                }
            }
        }
        for notice in judged.notices {
            if !self.notices.contains(&notice) {
                self.notices.push(notice);
            }
        }
    }
}

/// The sentence of the first rule of the policy in force that refuses `keys`, a scan finding of one
/// library; `None` when nothing refuses or the policy cannot judge it.
fn refused_by_policy(policy: &PolicyHandle, keys: &PluginScanKeys) -> Option<String> {
    policy
        .get()
        .judge_plugin_scan(keys)
        .ok()?
        .refused()
        .next()
        .map(SettingFinding::refusal_line)
}

/// `why` a pin refused a file, with the record the pin came from when it is known.
fn named(why: &str, origin: Option<&PinOrigin>) -> String {
    match origin {
        Some(origin) => format!("{why} ({origin})"),
        None => why.to_owned(),
    }
}

/// What the pin set and the profile say of the library or source file `path`, which was read as
/// `bytes` with digest `sha256`, recorded in `summary`. `Ok` when it may load: a pin accepts it,
/// or the profile only reports.
fn judge_bytes(
    profile: PluginProfile,
    pins: &PinSet,
    origins: &BTreeMap<String, PinOrigin>,
    policy: &PolicyHandle,
    summary: &mut PluginScanSummary,
    path: &Path,
    (bytes, sha256): (&[u8], &[u8; 32]),
) -> Result<(), String> {
    let shown = path.display().to_string();
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let digest = PeerId::from_bytes(*sha256);
    let signature = std::fs::read(path.with_file_name(format!("{file}.sig"))).ok();
    let check = pins.check_digested(&file, bytes, sha256, signature.as_deref(), &verify_ed25519);
    let verdict = match &check {
        PinCheck::Accepted(held) => format!("accepted: {held}"),
        PinCheck::Unpinned => "unpinned".to_owned(),
        PinCheck::Refused(why) => format!("refused: {}", named(why, origins.get(&file))),
    };
    let entry = LibraryCheck {
        path: shown.clone(),
        digest: digest.to_string(),
        verdict,
    };
    if !summary.checked.contains(&entry) {
        summary.checked.push(entry);
    }
    let mut notified = |notice: SettingsNotice| {
        if !summary.notices.contains(&notice) {
            summary.notices.push(notice);
        }
    };
    match (profile, check) {
        (PluginProfile::Strict, PinCheck::Accepted(_)) => Ok(()),
        (PluginProfile::Strict, PinCheck::Unpinned) => {
            let why =
                format!("{file} is not pinned ({digest}); `ai6 plugins pin` prints its entry");
            let line = format!("{shown}: {why}");
            if !summary.refused.contains(&line) {
                summary.refused.push(line);
            }
            let seen = Seen::new(&file, &digest, bytes, sha256, signature.as_deref());
            summary.found_library(&seen, "unpinned", pins);
            Err(why)
        }
        (PluginProfile::Strict, PinCheck::Refused(why)) => {
            let why = named(&why, origins.get(&file));
            let line = format!("{shown}: {why}");
            if !summary.refused.contains(&line) {
                summary.refused.push(line);
            }
            let seen = Seen::new(&file, &digest, bytes, sha256, signature.as_deref());
            summary.found_library(&seen, &format!("refused: {why}"), pins);
            Err(why)
        }
        (_, PinCheck::Unpinned) => {
            let mut keys = PluginScanKeys::default();
            if pins.libraries.is_empty() {
                keys.unpinned_without_pin_set = true;
            } else {
                keys.unpinned_with_pin_set = true;
            }
            // A rule that refuses this library keeps it out; the rest of the Station starts.
            if let Some(why) = refused_by_policy(policy, &keys) {
                let line = format!(
                    "{shown}: {file} is not pinned ({digest}) and loads under the profile `{}`, which the policy refuses: {why}",
                    ai6_diptel::word_of(&profile)
                );
                if !summary.refused.contains(&line) {
                    summary.refused.push(line);
                }
                return Err(why);
            }
            summary.policy_keys.absorb(&keys);
            notified(
                SettingsNotice::risk(NoticeKind::PluginUnpinned, format!("library {file}"))
                    .value(digest)
                    .detail(format!(
                        "not pinned, and loads because the plugin profile is {}",
                        ai6_diptel::word_of(&profile)
                    )),
            );
            Ok(())
        }
        (_, PinCheck::Refused(why)) => {
            let keys = PluginScanKeys {
                pin_mismatch: true,
                ..PluginScanKeys::default()
            };
            if let Some(refusal) = refused_by_policy(policy, &keys) {
                let line = format!(
                    "{shown}: {file} does not match its pin ({why}) and loads under the profile `{}`, which the policy refuses: {refusal}",
                    ai6_diptel::word_of(&profile)
                );
                if !summary.refused.contains(&line) {
                    summary.refused.push(line);
                }
                return Err(refusal);
            }
            summary.policy_keys.absorb(&keys);
            notified(
                SettingsNotice::fallback(NoticeKind::PluginMismatch, format!("library {file}"))
                    .value(digest)
                    .detail(format!(
                        "not accepted by its pin ({why}), and loads because the plugin profile is {}",
                        ai6_diptel::word_of(&profile)
                    )),
            );
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Checks one candidate against the policy, reading it, as a scan would, and records what the
/// pin set says. Nothing is mapped. A file that is not an AI6 library is skipped.
fn check_candidate(candidate: &Path, policy: &PluginPolicy, summary: &mut PluginScanSummary) {
    let shown = candidate.display().to_string();
    let not_ai6 = match probe(candidate) {
        Err(_) => Some("not a library this build can examine".to_owned()),
        // A source file runs code the Station maps, so it is checked as a library is.
        Ok(probed) if declares_source(&probed.declared) => None,
        Ok(probed) if !probed.entry => Some("no Guatiao entry symbol".to_owned()),
        Ok(probed) => declares_a_kind(&probed.declared).err(),
    };
    if let Some(reason) = not_ai6 {
        summary.skipped.push(format!("{shown}: {reason}"));
        return;
    }
    let bytes = match std::fs::read(candidate) {
        Ok(bytes) => bytes,
        Err(error) => {
            summary.failed.push(format!("{shown}: {error}"));
            return;
        }
    };
    let sha256: [u8; 32] = sha2::Sha256::digest(&bytes).into();
    let _ = judge_bytes(
        policy.profile,
        &policy.pins,
        &policy.origins,
        &policy.policy,
        summary,
        candidate,
        (&bytes, &sha256),
    );
}

/// What `bytes` declare, probed from a private copy that is removed again.
fn declared_in(bytes: &[u8]) -> Result<Declared, String> {
    use std::io::Write;
    let mut copy = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    copy.write_all(bytes).map_err(|error| error.to_string())?;
    copy.as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    let probed = probe(copy.path()).map_err(|error| error.to_string())?;
    if declares_source(&probed.declared) {
        return Ok(probed.declared);
    }
    if !probed.entry {
        return Err("no Guatiao entry symbol".to_owned());
    }
    declares_a_kind(&probed.declared)?;
    Ok(probed.declared)
}

/// What a scan read of one library, for [`PluginScanSummary::found_library`].
struct Seen<'a> {
    file: &'a str,
    digest: String,
    bytes: &'a [u8],
    sha256: &'a [u8; 32],
    signature: Option<&'a [u8]>,
}

impl<'a> Seen<'a> {
    fn new(
        file: &'a str,
        digest: &PeerId,
        bytes: &'a [u8],
        sha256: &'a [u8; 32],
        signature: Option<&'a [u8]>,
    ) -> Self {
        Self {
            file,
            digest: digest.to_string(),
            bytes,
            sha256,
            signature,
        }
    }
}

impl PluginScanSummary {
    /// Lists a library `strict` did not load as one a person could approve, once per file and
    /// digest.
    fn found_library(&mut self, seen: &Seen<'_>, verdict: &str, pins: &PinSet) {
        if self
            .found
            .iter()
            .any(|held| held.file == seen.file && held.digest == seen.digest)
        {
            return;
        }
        // What it declares is read from the very bytes that were hashed, not from the file again:
        // the file could have been replaced since.
        let declared = match declared_in(seen.bytes) {
            Ok(declared) => declared,
            Err(reason) => {
                self.failed.push(format!(
                    "{}: its declarations were not read: {reason}",
                    seen.file
                ));
                return;
            }
        };
        self.found.push(FoundLibrary {
            file: seen.file.to_owned(),
            digest: seen.digest.clone(),
            kinds: declared.kinds().map(str::to_owned).collect(),
            declared: declared
                .iter()
                .filter(|(key, _)| *key != "kind")
                .map(|(key, value)| format!("{key}={value}"))
                .collect(),
            verdict: verdict.to_owned(),
            signed: seen.signature.is_some(),
            publisher: seen
                .signature
                .and_then(|signature| {
                    pins.publisher_of(seen.file, seen.sha256, signature, &verify_ed25519)
                })
                .map(|key| key.to_string()),
        });
    }
}

/// Whether `signature` is `key`'s Ed25519 signature of `message`.
fn verify_ed25519(key: &PublisherKey, message: &[u8], signature: &[u8]) -> bool {
    UnparsedPublicKey::new(&ED25519, key.as_bytes())
        .verify(message, signature)
        .is_ok()
}

/// The file name a pin-set entry or a signature uses for the AI6 provider library at `path`.
fn provider_library_name(path: &Path) -> std::io::Result<String> {
    let not_one = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not an AI6 provider library, source file or script manifest",
        )
    };
    let is_manifest = path
        .file_name()
        .is_some_and(|name| sources::is_manifest_name(&name.to_string_lossy()));
    if is_manifest {
        let script =
            sources::read_manifest(path, &BundleLimits::default()).map_err(|_| not_one())?;
        if !script.kinds.iter().any(|kind| is_script_kind(kind)) {
            return Err(not_one());
        }
    } else {
        let probed = probe(path)?;
        if !declares_source(&probed.declared)
            && (!probed.entry || declares_a_kind(&probed.declared).is_err())
        {
            return Err(not_one());
        }
    }
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))
}

/// The pin-set entry that accepts the AI6 provider library at `path` by its digest: what
/// `ai6 plugins pin PATH` prints.
///
/// # Errors
///
/// Returns an error when the file cannot be read or is not an AI6 provider library.
pub fn pin_entry(path: &Path) -> std::io::Result<LibraryPin> {
    let file = provider_library_name(path)?;
    Ok(LibraryPin::digest(
        file,
        PeerId::from_bytes(sources::pinned_sha256(path)?),
    ))
}

/// The pin-set entry that accepts whatever `publisher` signed for the name of the AI6 provider
/// library at `path`: what `ai6 plugins pin --publisher KEY PATH` prints.
///
/// # Errors
///
/// Returns an error when the file cannot be read or is not an AI6 provider library.
pub fn publisher_entry(path: &Path, publisher: PublisherKey) -> std::io::Result<LibraryPin> {
    Ok(LibraryPin::signed_by(
        provider_library_name(path)?,
        publisher,
    ))
}

/// What a `strict` scan would say about the libraries on `paths` under `pins`, with nothing loaded:
/// `checked`, `refused`, `skipped`, `failed`, `unreadable` and `notices`.
pub fn check_libraries(paths: &[PathBuf], pins: &PinSet) -> PluginScanSummary {
    let policy = PluginPolicy {
        profile: PluginProfile::Strict,
        pins: pins.clone(),
        origins: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        bundle_limits: BundleLimits::default(),
        work_dir: None,
        policy: PolicyHandle::default(),
        limits: ScanLimits::default(),
    };
    check_libraries_under(paths, &policy)
}

/// The libraries on `paths` that the first pin written, `pins`, would leave refused: a Station
/// that holds any pin runs `strict`, which loads only what a pin accepts, so each other library
/// found there stops loading. Each is `PATH: verdict`.
pub fn refused_by_first_pin(paths: &[PathBuf], pins: &PinSet) -> Vec<String> {
    check_libraries(paths, pins)
        .checked
        .into_iter()
        .filter(|library| !library.verdict.starts_with("accepted"))
        .map(|library| format!("{}: {}", library.path, library.verdict))
        .collect()
}

/// [`check_libraries`] under `policy`'s own profile, pins and bundle limits instead of `strict`: what a
/// scan by a Station configured so would record, in `policy_keys` as well, with nothing loaded.
pub fn check_libraries_under(paths: &[PathBuf], policy: &PluginPolicy) -> PluginScanSummary {
    let mut summary = PluginScanSummary {
        profile: ai6_diptel::word_of(&policy.profile),
        policy_keys: plugin_scan_keys(policy),
        ..PluginScanSummary::default()
    };
    for candidate in candidates(paths, &mut summary) {
        check_candidate(&candidate, policy, &mut summary);
    }
    sources::check_scripts(
        paths,
        &policy.pins,
        policy.profile,
        &policy.bundle_limits,
        None,
        &mut summary,
    );
    summary
}

/// Whether `name` is a shared library's: `.so`, `.dll`, `.dylib`, or a versioned `.so.N`.
fn is_library_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let versioned = lower.rsplit_once(".so.").is_some_and(|(_, rest)| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
    });
    lower.ends_with(".so") || lower.ends_with(".dll") || lower.ends_with(".dylib") || versioned
}

/// The shared libraries in `dir` that no pin accepts.
fn stray_libraries(dir: &Path, pins: &PinSet) -> Vec<PathBuf> {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut strays: Vec<PathBuf> = listing
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .is_some_and(|name| is_library_name(&name.to_string_lossy()))
        })
        .filter(|path| {
            // A plugin or source file is judged by the scan itself, with the reason in `refused`.
            if let Ok(probed) = probe(path)
                && (declares_source(&probed.declared)
                    || (probed.entry && declares_a_kind(&probed.declared).is_ok()))
            {
                return false;
            }
            let Ok(bytes) = std::fs::read(path) else {
                return true;
            };
            let file = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let signature = std::fs::read(path.with_file_name(format!("{file}.sig"))).ok();
            let sha256: [u8; 32] = sha2::Sha256::digest(&bytes).into();
            !matches!(
                pins.check_digested(
                    &file,
                    &bytes,
                    &sha256,
                    signature.as_deref(),
                    &verify_ed25519
                ),
                PinCheck::Accepted(_)
            )
        })
        .collect();
    strays.sort();
    strays
}

/// Under `strict`, leaves out each plugin directory that holds a shared library no pin accepts,
/// and says in `failed` which one.
///
/// A library resolves its own imports beside itself (Windows beside the file, Linux through
/// `$ORIGIN`). Guatiao checks the import-table imports and `$ORIGIN` imports of a library it loads
/// under a check, but not a delay-loaded import or a library the plugin loads itself at run time
/// (`LoadLibrary`, `dlopen`), so such a file beside a pinned plugin would still run unchecked.
/// Keep this until Guatiao covers those two.
fn refuse_strays(
    paths: &[PathBuf],
    policy: &PluginPolicy,
    summary: &mut PluginScanSummary,
) -> Vec<PathBuf> {
    if policy.profile != PluginProfile::Strict {
        return paths.to_vec();
    }
    let mut kept = Vec::new();
    for path in paths {
        let dir = if path.is_dir() {
            path.clone()
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or_default()
        };
        let strays = stray_libraries(&dir, &policy.pins);
        if strays.is_empty() {
            kept.push(path.clone());
        } else {
            for stray in strays {
                summary.failed.push(format!(
                    "{}: nothing in {} is loaded: no pin accepts this library, which a plugin beside it would resolve its imports to",
                    stray.display(),
                    dir.display()
                ));
            }
        }
    }
    kept
}

/// A publisher's Ed25519 key: what signs provider libraries for a `publisher` entry. It belongs
/// on the host that builds them; a Station needs only [`PublisherSigner::public_key`].
#[derive(Debug)]
pub struct PublisherSigner(Ed25519KeyPair);

impl PublisherSigner {
    /// Makes a key and writes it to `path` as PKCS#8 DER, readable by this user alone (`0600` on
    /// Unix, an access list of its own on Windows). The key never leaves that file.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` when `path` exists, which is left as it was; otherwise the filesystem's
    /// error, or the system's when its random source fails.
    pub fn generate(path: &Path) -> std::io::Result<Self> {
        let document = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
            .map_err(|_| std::io::Error::other("the system's random source failed"))?;
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)?;
        }
        crate::private_file::create_new(path, document.as_ref())?;
        Self::from_der(document.as_ref())
    }

    /// Reads a PKCS#8 Ed25519 key, DER or PEM, from `path`: what [`PublisherSigner::generate`] or
    /// `openssl genpkey -algorithm ed25519` wrote.
    ///
    /// # Errors
    ///
    /// The filesystem's error, or `InvalidData` when it holds no such key. No message holds any
    /// of the file's text.
    pub fn read(path: &Path) -> std::io::Result<Self> {
        let bytes = zeroize::Zeroizing::new(std::fs::read(path)?);
        if !bytes.starts_with(b"-----") {
            return Self::from_der(&bytes);
        }
        let der = PrivatePkcs8KeyDer::from_pem_slice(&bytes).map_err(|_| not_a_key())?;
        Self::from_der(der.secret_pkcs8_der())
    }

    fn from_der(der: &[u8]) -> std::io::Result<Self> {
        Ed25519KeyPair::from_pkcs8_maybe_unchecked(der)
            .map(Self)
            .map_err(|_| not_a_key())
    }

    /// The key a `publisher` entry names.
    ///
    /// # Panics
    ///
    /// Never: an Ed25519 public key is 32 bytes.
    pub fn public_key(&self) -> PublisherKey {
        let bytes: [u8; 32] = self
            .0
            .public_key()
            .as_ref()
            .try_into()
            .expect("an Ed25519 public key is 32 bytes");
        PublisherKey::from_bytes(bytes)
    }

    /// Signs the AI6 provider library at `path`, over [`publisher_message`] for its file name and
    /// SHA-256, and writes the signature to `FILE.sig` beside it, replacing any there. Returns
    /// that path.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read or is not an AI6 provider library, or the
    /// signature cannot be written.
    pub fn sign(&self, path: &Path) -> std::io::Result<PathBuf> {
        let file = provider_library_name(path)?;
        let sha256 = sources::pinned_sha256(path)?;
        let signature = self.0.sign(&publisher_message(&file, &sha256));
        let written = path.with_file_name(format!("{file}.sig"));
        let (folder, name) = Folder::of_file(&written)?;
        folder.replace(&name, signature.as_ref(), Access::Default)?;
        Ok(written)
    }
}

fn not_a_key() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "not a PKCS#8 Ed25519 private key",
    )
}

fn providers(registry: &Registry, kind: &str) -> Vec<ProviderInfo> {
    registry
        .providers(kind)
        .map(|provider| ProviderInfo {
            id: provider.id().to_string(),
            name: provider.display_name().to_string(),
            unavailable: provider.available().err().map(str::to_string),
        })
        .collect()
}

fn build<K>(
    registry: &Registry,
    provider: &str,
    config: Option<&Value>,
) -> Result<Box<K>, PluginBuildError>
where
    K: ?Sized + Kind,
    Box<K>: From<Instance<K>>,
{
    let offer = registry
        .offer::<K>(provider)
        .ok_or_else(|| PluginBuildError::NotFound {
            provider: provider.to_owned(),
        })?
        .map_err(|_: KindMismatch| PluginBuildError::WrongKind {
            provider: provider.to_owned(),
        })?;
    if let Err(reason) = offer.available() {
        return Err(PluginBuildError::Unavailable {
            provider: provider.to_owned(),
            reason: reason.to_string(),
        });
    }
    let refused = |error: InstantiateError| {
        let reason = error.to_string();
        if error.status() == Status::GUATIAO_ERR_BAD_VALUE {
            PluginBuildError::InvalidConfiguration {
                provider: provider.to_owned(),
                reason,
            }
        } else {
            PluginBuildError::Refused {
                provider: provider.to_owned(),
                reason,
            }
        }
    };
    match config {
        Some(config) => offer
            .instantiate(config)
            .map(Box::<K>::from)
            .map_err(refused),
        None => {
            if let Some(instance) = offer.boxed() {
                return Ok(instance);
            }
            // A provider whose settings all have defaults is built with them. What it says of
            // those, on this host, is passed on.
            let required = || PluginBuildError::ConfigurationRequired {
                provider: provider.to_owned(),
            };
            let defaults =
                guatiao::ToValue::to_value(&std::collections::BTreeMap::<String, String>::new())
                    .map_err(|_| required())?;
            let offer = registry
                .offer::<K>(provider)
                .and_then(Result::ok)
                .ok_or_else(required)?;
            offer
                .instantiate(&defaults)
                .map(Box::<K>::from)
                .map_err(|error| match error {
                    InstantiateError::Invalid(_) => required(),
                    error => refused(error),
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use guatiao::ToValue;

    use super::*;

    mod stored_files;

    /// What a provider says of settings a secret was read into may quote it, so it is not passed on.
    #[test]
    fn a_refusal_of_settings_that_hold_a_read_secret_is_withheld() {
        let refusals = || {
            let (provider, reason) = ("p".to_owned(), "pl4nted is no address".to_owned());
            [
                PluginBuildError::InvalidConfiguration {
                    provider: provider.clone(),
                    reason: reason.clone(),
                },
                PluginBuildError::Refused { provider, reason },
            ]
        };
        for secret in [true, false] {
            let given = Given {
                config: Value::from(guatiao::Map::new()),
                secret,
                read: SecretSet::default(),
            };
            for refusal in refusals() {
                let told = given.told(refusal).to_string();
                assert!(told.contains("`p`"), "{told}");
                assert_eq!(told.contains("pl4nted"), !secret, "{told}");
            }
        }
    }

    #[test]
    fn a_scan_names_the_directories_it_looked_in() {
        let directory = tempfile::tempdir().unwrap();
        let plugins = Plugins::scan(&[directory.path().to_path_buf()]);
        assert_eq!(
            plugins.scan_summary().scanned,
            [directory.path().display().to_string()]
        );
        assert!(plugins.scan_summary().loaded.is_empty());
        assert!(
            refused_by_first_pin(&[directory.path().to_path_buf()], &PinSet::new()).is_empty(),
            "an empty directory has no library for a pin to refuse"
        );
        assert!(Plugins::scan(&[]).scan_summary().scanned.is_empty());
    }

    /// A terminal whose `tty` answer comes from its configuration, `true` without one.
    #[derive(guatiao::Provider)]
    #[provider(Terminal, id = "mock-x", name = "Configured mock", config = MockXConfig, form = MockXConfig)]
    struct MockX {
        tty: bool,
    }

    #[derive(
        guatiao::ToValue, guatiao::FromValue, guatiao::Schema, guatiao_intake::Form, Debug, Clone,
    )]
    #[map(crate = ::guatiao)]
    struct MockXConfig {
        /// Whether the terminal has a tty.
        #[schema(title = "Has a tty")]
        #[map(default = true)]
        tty: bool,
    }

    impl From<MockXConfig> for MockX {
        fn from(config: MockXConfig) -> Self {
            Self { tty: config.tty }
        }
    }

    impl Terminal for MockX {
        fn spawn(
            &self,
            _spec: &Value,
        ) -> Result<
            guatiao::library::Object<dyn crate::directorates::q::terminal::TerminalRun>,
            guatiao::library::ProviderError,
        > {
            Err(guatiao::library::ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                "starts nothing",
            ))
        }

        fn tty(&self) -> bool {
            self.tty
        }
    }

    mod mock_x {
        use super::*;

        crate::guatiao::local_providers!(id = "ai6-mock-x", version = "0.0.0", providers = [MockX]);
    }

    fn mock_x() -> Plugins {
        let mut registry = Registry::new("ai6-mock-x", env!("CARGO_PKG_VERSION"));
        registry
            .register_local("ai6-mock-x", mock_x::library)
            .expect("the mock registers");
        Plugins::from_registry(registry)
    }

    #[test]
    fn every_kind_a_linked_provider_serves_is_in_the_kind_document_but_the_native_only_one() {
        // `from_registry` registers every provider this build links.
        let registry = Registry::new("ai6-kinds", env!("CARGO_PKG_VERSION"));
        let plugins = Plugins::from_registry(registry);
        let catalog = plugins.catalog();
        let served: Vec<&str> = catalog
            .iter()
            .flat_map(|entry| entry.kinds.iter().map(String::as_str))
            .collect();
        assert!(
            served.contains(&GUACARA_KIND) && served.contains(&"ai6_account_provider"),
            "the linked providers did not register: {served:?}"
        );
        let missing: BTreeSet<String> =
            guatiao::library::kind::undescribed_kinds(&crate::kinds::json(), served)
                .expect("the document is a kind description document")
                .into_iter()
                .collect();
        // `account_provider` is the one kind left out: only native libraries serve it (a script is refused it), so
        // no script author needs it described.
        let outside: BTreeSet<String> = ["account_provider".to_owned()].into();
        assert_eq!(
            missing, outside,
            "a provider serves a kind crate::kinds::KINDS does not describe (add it to KINDS), or account_provider              is now described (drop it here)"
        );
    }

    #[test]
    fn the_catalog_reports_each_provider_with_its_schema_and_form() {
        let catalog = mock_x().catalog();
        let entry = catalog
            .iter()
            .find(|entry| entry.id == "mock-x")
            .expect("the provider is reported");
        assert!(entry.serves(<dyn Terminal>::NAME), "{:?}", entry.kinds);
        assert_eq!(entry.name, "Configured mock");
        let schema = entry.schema_ref().expect("it takes a configuration");
        assert_eq!(
            schema.find("tty").expect("it declares tty").title(),
            "Has a tty"
        );
        let form = entry.form.as_ref().expect("it declares a form");
        assert!(
            guatiao::TryAsRef::<guatiao::Map>::try_as_ref(&**form).is_some(),
            "{form:?}"
        );
        assert!(entry.digest.starts_with("sha256:"));
        // A built-in secret provider is reported in the same way, with no change here.
        assert!(catalog.iter().any(|entry| entry.serves(GUACARA_KIND)));
        // Past the budget the schema and form go and the digest stays.
        let bare = entry.clone().without_schema();
        assert!(bare.schema.is_none() && bare.form.is_none() && bare.schema_omitted);
        assert_eq!(bare.digest, entry.digest);
    }

    #[test]
    fn an_account_providers_entry_lists_its_kinds_with_their_schemas() {
        let catalog = Plugins::scan(&[]).catalog();
        let entry = catalog
            .iter()
            .find(|entry| entry.id == "anthropic_accounts")
            .expect("the Anthropic account provider is linked in");
        assert!(entry.serves(ACCOUNT_PROVIDER_KIND), "{:?}", entry.kinds);
        let [kind] = entry.account_kinds.as_slice() else {
            panic!("one kind: {:?}", entry.account_kinds);
        };
        assert_eq!(kind.id, "anthropic-api-key");
        assert_eq!(kind.provides, ["anthropic-api"]);
        assert!(kind.key && !kind.notices.is_empty());
        assert!(
            kind.endpoints
                .iter()
                .any(|endpoint| endpoint.key.as_deref() == Some("base_url")
                    && endpoint.default.is_some()),
            "{:?}",
            kind.endpoints
        );
        let settings = kind.settings.as_deref().expect("its settings schema");
        assert_eq!(
            crate::providers::credential_keys(settings),
            ["api_key"],
            "the credential is the property its schema marks sensitive"
        );
        let schema = guatiao::schema::read::SchemaRef::new(settings).expect("a schema");
        assert!(schema.find("base_url").is_some());
        assert!(kind.form.is_some(), "the form the schema implies");
        assert!(
            !kind.logins.is_empty() && kind.logins.iter().all(|login| !login.title.is_empty()),
            "{:?}",
            kind.logins
        );
        // Past the budget the schemas and forms go, the kinds and the digest stay.
        let bare = entry.clone().without_schema();
        assert!(bare.schema_omitted);
        assert_eq!(bare.account_kinds[0].id, "anthropic-api-key");
        assert!(
            bare.account_kinds[0].settings.is_some() && bare.account_kinds[0].form.is_none(),
            "the schema that tells a credential from a setting stays"
        );
        assert_eq!(bare.digest, entry.digest);
        // The OpenAI key is its vendor's, and a provider that is no account provider lists none.
        let openai = catalog
            .iter()
            .find(|entry| entry.id == "openai_accounts")
            .expect("the OpenAI account provider is linked in");
        assert_eq!(openai.account_kinds[0].id, "openai-api-key");
        // LiteLLM and Open WebUI provide both API standards and sign a person in; each lists its methods.
        for (provider, kind, method) in [
            ("litellm_accounts", "litellm", "litellm-sso"),
            ("openwebui_accounts", "openwebui", "openwebui-password"),
        ] {
            let entry = catalog
                .iter()
                .find(|entry| entry.id == provider)
                .unwrap_or_else(|| panic!("{provider} is linked in"));
            let listed = entry
                .account_kinds
                .iter()
                .find(|listed| listed.id == kind)
                .unwrap_or_else(|| panic!("{provider} lists {kind}"));
            assert_eq!(listed.provides, ["openai-api", "anthropic-api"], "{kind}");
            assert!(
                listed.logins.iter().any(|login| login.id == method),
                "{kind}: {:?}",
                listed.logins
            );
            assert!(listed.settings.is_some() && listed.form.is_some(), "{kind}");
        }
        assert!(
            catalog
                .iter()
                .filter(|entry| !entry.serves(ACCOUNT_PROVIDER_KIND))
                .all(|entry| entry.account_kinds.is_empty())
        );
    }

    #[test]
    fn a_rust_account_provider_answers_through_the_ai6_kind_and_ignores_the_host() {
        use ai6_api::account::{AccountHostContext, NoAccountHost};
        use coqui_acp_api::{AccountKeeper as _, ProcessSpawner as _};
        let plugins = mock_x();
        let provider = plugins
            .account_provider(account_testing::PROVIDER, None)
            .expect("a provider of coqui-acp's kind is built wrapped");
        let offer = provider.offers().expect("offers pass through");
        assert_eq!(offer.kinds[0].id, account_testing::KIND);
        let grant = coqui_acp_api::AccountGrant::new("pool/native", account_testing::KIND);
        let usage = provider
            .usage(
                coqui_acp_api::AccountUsageQuery::new(grant),
                coqui_acp_harness::LocalSpawner::new().into_object(),
                crate::directorates::q::harness_accounts::NoKeeper.into_object(),
                NoAccountHost::object(AccountHostContext::new("station-a")),
            )
            .expect("the read passes through");
        assert_eq!(usage.account.as_deref(), Some("pool/native"));
        assert_eq!(account_testing::asked_of("pool/native").len(), 1);
        assert!(
            plugins.account_provider("no-such-provider", None).is_err(),
            "an unknown id is still refused"
        );
    }

    #[test]
    fn an_account_provider_whose_offers_fail_reports_no_kinds_and_says_why() {
        // A provider of the kind that cannot be built has no `offers()` to read.
        let entries = account_kinds(&mock_x(), "mock-x");
        let why = entries.expect_err("mock-x is no account provider");
        assert!(why.contains("its account kinds could not be read"), "{why}");
    }

    #[test]
    fn a_station_record_provider_table_configures_a_provider_built_with_none() {
        assert!(mock_x().terminal("mock-x", None).unwrap().tty());
        let record: BTreeMap<String, ChosenSettings> =
            crate::directorates::m::records::from_toml::<
                crate::directorates::m::config::StationRuntime,
            >(
                "[providers.mock-x]
tty = false
",
            )
            .unwrap()
            .providers;
        let configured = mock_x().provider_configs(record);
        assert!(!configured.terminal("mock-x", None).unwrap().tty());
        let own = MockXConfig { tty: true }.to_value().unwrap();
        assert!(configured.terminal("mock-x", Some(&own)).unwrap().tty());
    }

    #[test]
    fn construction_reports_a_missing_provider_by_kind() {
        let plugins = Plugins::scan(&[]);
        assert!(matches!(
            plugins.handler("claude", None),
            Err(PluginBuildError::NotFound { provider }) if provider == "claude"
        ));
        assert!(matches!(
            plugins.terminal("pty", None),
            Err(PluginBuildError::NotFound { provider }) if provider == "pty"
        ));
        assert!(matches!(
            plugins.safehouse("worktree", None),
            Err(PluginBuildError::NotFound { provider }) if provider == "worktree"
        ));
        assert!(matches!(
            plugins.transport_sources("nonesuch", None),
            Err(PluginBuildError::NotFound { provider }) if provider == "nonesuch"
        ));
        assert!(matches!(
            plugins.source("github", None),
            Err(PluginBuildError::NotFound { provider }) if provider == "github"
        ));
        assert!(matches!(
            plugins.authenticator("password", None),
            Err(PluginBuildError::NotFound { provider }) if provider == "password"
        ));
        assert!(matches!(
            plugins.directory("people", None),
            Err(PluginBuildError::NotFound { provider }) if provider == "people"
        ));
        assert!(matches!(
            plugins.authorizer("roles", None),
            Err(PluginBuildError::NotFound { provider }) if provider == "roles"
        ));
    }

    /// The directory Cargo builds the access plugins that the dev-dependencies name (never used in
    /// code) in.
    fn plugin_directory() -> PathBuf {
        crate::test_binaries::library_directory().expect("the access plugins are built")
    }

    /// The plugins Cargo built, scanned once for every test: a verified load keeps a
    /// copy of each library in memory for the life of the process, so each scan would cost the
    /// size of every library again.
    fn shared_plugins() -> &'static Plugins {
        static SCANNED: std::sync::OnceLock<Plugins> = std::sync::OnceLock::new();
        SCANNED.get_or_init(|| Plugins::scan(&[plugin_directory()]))
    }

    fn text(value: &str) -> Value {
        value.to_owned().to_value().unwrap()
    }

    fn list(values: Vec<Value>) -> Value {
        std::collections::VecDeque::from(values).to_value().unwrap()
    }

    fn object(entries: Vec<(&str, Value)>) -> Value {
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect::<std::collections::BTreeMap<String, Value>>()
            .to_value()
            .unwrap()
    }

    #[test]
    fn the_shared_access_plugins_load_under_their_ids() {
        let plugins = shared_plugins();
        let ids = |providers: Vec<ProviderInfo>| -> Vec<String> {
            providers.into_iter().map(|provider| provider.id).collect()
        };
        let authenticators = ids(plugins.authenticators());
        for id in [
            "coqui_access_password",
            "coqui_access_key",
            "coqui_access_ldap",
            "coqui_access_proxy",
            "coqui_access_mtls",
        ] {
            assert!(
                authenticators.iter().any(|loaded| loaded == id),
                "{id} in {authenticators:?}; {:?}",
                plugins.scan_summary()
            );
        }
        let directories = ids(plugins.directories());
        for id in [
            "coqui_access_password",
            "coqui_access_key",
            "coqui_access_ldap",
            "coqui_access_mtls",
        ] {
            assert!(directories.iter().any(|loaded| loaded == id), "{id}");
        }
        assert!(ids(plugins.authorizers()).contains(&"coqui_roles".to_owned()));
        assert!(ids(plugins.account_managers()).contains(&"coqui_access_password".to_owned()));
        assert!(plugins.scan_summary().failed.is_empty());
    }

    /// Whether this host lets the provider be built with its defaults or not, the answer is the
    /// provider's own, never that it has to be configured.
    #[test]
    fn a_provider_that_refuses_its_defaults_on_this_host_says_why() {
        match shared_plugins().directory("coqui_access_system", None) {
            Ok(_) => {}
            Err(PluginBuildError::InvalidConfiguration { reason, .. }) => {
                assert!(reason.contains("account_check"), "{reason}");
            }
            Err(other) => panic!("{other}"),
        }
    }

    #[test]
    fn the_password_provider_reads_a_file_source_and_logs_a_person_in() {
        use crate::{AccountPut, Attempt, Verdict};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("accounts.toml");
        let plugins = shared_plugins();
        let config = object(vec![
            (
                "source",
                object(vec![(
                    "file",
                    object(vec![
                        ("path", text(path.to_str().unwrap())),
                        ("format", text("toml")),
                    ]),
                )]),
            ),
            (
                "argon2",
                object(vec![
                    ("memory_kib", 64_u32.to_value().unwrap()),
                    ("iterations", 1_u32.to_value().unwrap()),
                ]),
            ),
        ]);
        let accounts = plugins
            .accounts("coqui_access_password", Some(&config))
            .unwrap();
        accounts
            .put(AccountPut {
                name: "007".to_owned(),
                secret: Some("correct horse".to_owned()),
                groups: Some(vec!["field".to_owned()]),
                ..AccountPut::default()
            })
            .unwrap();
        let authenticator = plugins
            .authenticator("coqui_access_password", Some(&config))
            .unwrap();
        let people = plugins
            .directory("coqui_access_password", Some(&config))
            .unwrap();
        let attempt = |secret: &str| Attempt {
            name: Some("007".to_owned()),
            secret: Some(secret.to_owned()),
            ..Attempt::default()
        };
        assert_eq!(
            authenticator.authenticate(attempt("wrong")).unwrap(),
            Verdict::Invalid
        );
        let Verdict::Valid(lookup) = authenticator
            .authenticate(attempt("correct horse"))
            .unwrap()
        else {
            panic!("the stored account should log in");
        };
        let person = people.lookup(lookup.clone()).unwrap().unwrap();
        assert_eq!(person.name, "007");
        assert_eq!(person.groups, ["field"]);

        // Loaded behind a cache, the directory answers a repeated lookup from memory until
        // the account changes.
        let cached = plugins
            .cached_directory(
                "coqui_access_password",
                Some(&config),
                CacheOptions::default(),
            )
            .unwrap();
        assert_eq!(cached.options(), CacheOptions::default());
        assert_eq!(cached.lookup(lookup.clone()).unwrap().unwrap().name, "007");
        accounts.remove("007".to_owned()).unwrap();
        assert!(
            cached.lookup(lookup.clone()).unwrap().is_some(),
            "kept for the cache's ttl"
        );
        cached.invalidate(&lookup);
        assert!(cached.lookup(lookup).unwrap().is_none());
    }

    /// A directory under the build's own output: a library loaded from it stays mapped for
    /// the test process, so Windows cannot remove it when the test ends, and `cargo clean`
    /// then does.
    fn scratch() -> tempfile::TempDir {
        let parent = plugin_directory().join("plugin-scratch");
        std::fs::create_dir_all(&parent).unwrap();
        tempfile::tempdir_in(parent).unwrap()
    }

    #[test]
    fn what_a_check_records_for_the_policy_survives_the_summary_it_is_added_to() {
        let mut scan = PluginScanSummary::default();
        let mut check = PluginScanSummary::default();
        check.policy_keys.pin_mismatch = true;
        check.policy_keys.unpinned_with_pin_set = true;
        scan.policy_keys.profile_off = true;
        scan.absorb(check);
        assert!(
            scan.policy_keys.pin_mismatch
                && scan.policy_keys.unpinned_with_pin_set
                && scan.policy_keys.profile_off,
            "{:?}",
            scan.policy_keys
        );
    }

    /// The default policy refuses a library that does not match its pin, and `open` does not.
    fn open_policy() -> PolicyHandle {
        use crate::directorates::m::policies::{PoliciesRecord, PolicyLayers};
        PolicyHandle::new(Arc::new(
            PolicyLayers::fresh()
                .unwrap()
                .with_record(PoliciesRecord {
                    using: "open".to_owned(),
                    ..PoliciesRecord::default()
                })
                .unwrap()
                .effective()
                .unwrap(),
        ))
    }

    #[test]
    fn under_report_a_library_a_refusing_rule_names_is_kept_out_and_the_rest_starts() {
        let (directory, _, _) = one_library();
        // The records name this file and other bytes: the library does not match its pin.
        let pins = PinSet::new().library(LibraryPin::digest(
            file_name(),
            library_pin(b"some other library"),
        ));
        let scan = |handle: PolicyHandle| {
            PluginPolicy::builder(Some(pins.clone()))
                .profile(PluginProfile::Report)
                .policy_handle(handle)
                .build()
                .scan(&[directory.path().to_path_buf()])
        };

        // The shipped `default` refuses it: it is not loaded, the scan says why, and nothing it
        // sets would refuse the Station's start.
        let kept_out = scan(PolicyHandle::default());
        let summary = kept_out.scan_summary();
        assert!(!has_roles(&kept_out), "{summary:?}");
        assert!(
            summary
                .refused
                .iter()
                .any(|line| line.contains("which the policy refuses")
                    && line.contains("pin_mismatch")),
            "{:?}",
            summary.refused
        );
        assert!(
            !summary.policy_keys.pin_mismatch,
            "{:?}",
            summary.policy_keys
        );

        // A policy a person chose that only reports loads it and records the key.
        let loaded = scan(open_policy());
        assert!(has_roles(&loaded), "{:?}", loaded.scan_summary());
        assert!(loaded.scan_summary().policy_keys.pin_mismatch);
    }

    /// A directory holding one provider library, the roles plugin, as `roles.EXT`.
    fn one_library() -> (tempfile::TempDir, PathBuf, Vec<u8>) {
        let original = crate::test_binaries::built_library("coqui_roles_plugin")
            .expect("the roles plugin is built");
        let directory = scratch();
        let library = directory.path().join(format!("roles.{DLL_EXTENSION}"));
        let bytes = std::fs::read(original).unwrap();
        std::fs::write(&library, &bytes).unwrap();
        (directory, library, bytes)
    }

    fn file_name() -> String {
        format!("roles.{DLL_EXTENSION}")
    }

    fn has_roles(plugins: &Plugins) -> bool {
        plugins
            .authorizers()
            .iter()
            .any(|provider| provider.id == "coqui_roles")
    }

    /// The library with its last byte changed: still a library a probe reads, other bytes.
    fn tamper(library: &Path) {
        let mut bytes = std::fs::read(library).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x5a;
        std::fs::write(library, bytes).unwrap();
    }

    #[test]
    fn a_pinned_library_loads_through_the_verified_load() {
        let (directory, library, bytes) = one_library();
        let pins = PinSet::new().library(LibraryPin::digest(file_name(), library_pin(&bytes)));
        let policy = PluginPolicy::new(Some(pins));
        assert_eq!(
            policy.profile(),
            PluginProfile::Strict,
            "a pin set defaults to strict"
        );

        let plugins = policy.scan(&[directory.path().to_path_buf()]);
        let summary = plugins.scan_summary();
        assert!(has_roles(&plugins), "{summary:?}");
        assert!(
            summary.refused.is_empty() && summary.notices.is_empty(),
            "{summary:?}"
        );
        let check = &summary.checked[0];
        assert_eq!(check.digest, library_pin(&bytes).to_string());
        assert!(
            check.verdict.starts_with("accepted: pin sha256:"),
            "{check:?}"
        );
        assert_eq!(summary.loaded, [library.display().to_string()]);
        // What Guatiao says it mapped is the digest the pin accepted, with no allowance given.
        let provider = plugins.registry.providers_of("coqui_roles").next().unwrap();
        let loaded = plugins.registry.library_of(provider).unwrap();
        let verified = loaded.verified().expect("loaded under the verified load");
        assert_eq!(verified.sha256, check.digest);
        assert!(verified.allowances.is_empty(), "{verified:?}");
        assert_eq!(loaded.digest().unwrap().as_deref(), Some(&*check.digest));
        let catalog = plugins.catalog();
        let roles = catalog
            .iter()
            .find(|entry| entry.id == "coqui_roles")
            .expect("the roles plugin is cataloged");
        assert_eq!(roles.library.as_deref(), Some(&*check.digest));
    }

    #[test]
    fn a_refusal_names_the_record_that_pinned_the_file() {
        let (directory, library, bytes) = one_library();
        let pin = library_pin(&bytes);
        tamper(&library);
        let found = library_pin(&std::fs::read(&library).unwrap());
        let pins = PinSet::new().library(LibraryPin::digest(file_name(), pin));
        let origin = PinOrigin::new(
            crate::ConfigScope::of_station("a"),
            crate::ConfigRevision::new(7),
            Some(found.to_string()),
        );
        let plugins = PluginPolicy::builder(Some(pins))
            .pin_origins(BTreeMap::from([(file_name(), origin)]))
            .build()
            .scan(&[directory.path().to_path_buf()]);
        let summary = plugins.scan_summary();
        let named = format!(
            "expected {pin}, found {found} (pinned by the station:a record, revision 7; the global record pins {found})"
        );
        assert!(summary.refused[0].contains(&named), "{summary:?}");
        assert!(summary.found[0].verdict.contains(&named), "{summary:?}");
    }

    #[test]
    fn a_changed_byte_is_refused_under_strict_with_both_digests() {
        let (directory, library, bytes) = one_library();
        let pin = library_pin(&bytes);
        tamper(&library);
        let found = library_pin(&std::fs::read(&library).unwrap());
        let pins = PinSet::new().library(LibraryPin::digest(file_name(), pin));

        let plugins = PluginPolicy::new(Some(pins)).scan(&[directory.path().to_path_buf()]);
        let summary = plugins.scan_summary();
        assert!(!has_roles(&plugins));
        assert_eq!(summary.refused.len(), 1, "{summary:?}");
        assert!(
            summary.refused[0].contains(&format!("expected {pin}, found {found}")),
            "{summary:?}"
        );
        assert!(summary.loaded.is_empty());
        // Refused, so nothing of the library was mapped: Guatiao holds no provider of it.
        assert!(
            plugins
                .registry
                .providers_of("coqui_roles")
                .next()
                .is_none()
        );
        assert!(
            summary.failed.is_empty(),
            "a refusal is reported once, in `refused`: {summary:?}"
        );
    }

    #[test]
    fn report_loads_an_unpinned_or_unmatched_library_and_lists_it() {
        let (directory, library, bytes) = one_library();
        let plugins = Plugins::scan(&[directory.path().to_path_buf()]);
        let summary = plugins.scan_summary();
        assert_eq!(summary.profile, "report");
        assert!(has_roles(&plugins));
        let digest = library_pin(&bytes).to_string();
        let unpinned = &summary.notices[0];
        assert_eq!(
            unpinned.class,
            crate::station::settings_status::SettingsClass::RiskStatus
        );
        assert_eq!(unpinned.kind, NoticeKind::PluginUnpinned);
        assert!(
            crate::station::settings_status::log_line("ai6", unpinned).starts_with("ai6: info:")
        );
        assert!(
            summary
                .notices
                .iter()
                .any(|notice| notice.line().contains("not pinned")
                    && notice.value.as_deref() == Some(digest.as_str())),
            "{summary:?}"
        );

        // A loaded library stays mapped (and on Windows, locked): change a fresh copy.
        let (changed, changed_library, _) = one_library();
        tamper(&changed_library);
        drop(library);
        let pins = PinSet::new().library(LibraryPin::digest(file_name(), library_pin(&bytes)));
        // The shipped `default` refuses a library that does not match its pin even under `report`,
        // and keeps that library out; a policy that only reports lets it load.
        let refused = PluginPolicy::new(Some(pins.clone()))
            .into_builder()
            .profile(PluginProfile::Report)
            .build()
            .scan(&[changed.path().to_path_buf()]);
        assert!(!has_roles(&refused), "the default policy refuses it");
        let policy = PluginPolicy::new(Some(pins))
            .into_builder()
            .profile(PluginProfile::Report)
            .policy_handle(open_policy())
            .build();
        let plugins = policy.scan(&[changed.path().to_path_buf()]);
        assert!(has_roles(&plugins), "report still loads it");
        let unmatched = &plugins.scan_summary().notices[0];
        assert_eq!(unmatched.kind, NoticeKind::PluginMismatch);
        let said = crate::station::settings_status::log_line("ai6", unmatched);
        assert!(said.starts_with("ai6: warning:"), "{said}");
        assert!(
            said.contains("expected") && said.contains("found"),
            "{said}"
        );
        assert!(
            plugins
                .scan_summary()
                .notices
                .iter()
                .any(|notice| notice.line().contains("not accepted by its pin")),
            "{:?}",
            plugins.scan_summary()
        );
    }

    #[test]
    fn strict_refuses_an_unpinned_library_and_off_loads_it_with_a_notice() {
        let (directory, _library, _bytes) = one_library();
        let strict = PluginPolicy::new(Some(PinSet::new()));
        let plugins = strict.scan(&[directory.path().to_path_buf()]);
        assert!(!has_roles(&plugins));
        assert!(plugins.scan_summary().refused[0].contains("is not pinned"));

        let off = strict.into_builder().profile(PluginProfile::Off).build();
        let plugins = off.scan(&[directory.path().to_path_buf()]);
        assert!(has_roles(&plugins));
        assert_eq!(
            plugins.scan_summary().notices[0].path,
            "station.plugins.profile"
        );
    }

    fn publisher() -> (ring::signature::Ed25519KeyPair, PublisherKey) {
        use ring::signature::KeyPair;
        let random = ring::rand::SystemRandom::new();
        let document = ring::signature::Ed25519KeyPair::generate_pkcs8(&random).unwrap();
        let pair = ring::signature::Ed25519KeyPair::from_pkcs8(document.as_ref()).unwrap();
        let key = PublisherKey::from_bytes(pair.public_key().as_ref().try_into().unwrap());
        (pair, key)
    }

    fn sign(pair: &ring::signature::Ed25519KeyPair, library: &Path) {
        use sha2::{Digest, Sha256};
        let digest: [u8; 32] = Sha256::digest(std::fs::read(library).unwrap()).into();
        let file = library.file_name().unwrap().to_str().unwrap();
        let message = crate::directorates::registry::bona_fides::publisher_message(file, &digest);
        let mut signature = library.as_os_str().to_owned();
        signature.push(".sig");
        std::fs::write(signature, pair.sign(&message).as_ref()).unwrap();
    }

    #[test]
    fn a_signed_library_renamed_into_another_providers_slot_is_refused() {
        let (directory, library, bytes) = one_library();
        let (pair, key) = publisher();
        sign(&pair, &library);
        // The same bytes and signature, put where another provider's library goes.
        let other = format!("other.{DLL_EXTENSION}");
        let slot = scratch();
        std::fs::write(slot.path().join(&other), &bytes).unwrap();
        let mut signature = library.as_os_str().to_owned();
        signature.push(".sig");
        std::fs::copy(signature, slot.path().join(format!("{other}.sig"))).unwrap();
        drop(directory);
        let policy = PluginPolicy::new(Some(
            PinSet::new().library(LibraryPin::signed_by(other, key)),
        ));
        let plugins = policy.scan(&[slot.path().to_path_buf()]);
        assert!(!has_roles(&plugins), "{:?}", plugins.scan_summary());
        assert!(
            plugins.scan_summary().refused[0]
                .contains(&format!("publisher {key}: the signature does not verify")),
            "{:?}",
            plugins.scan_summary()
        );
    }

    #[test]
    fn a_library_its_publisher_signed_loads_and_a_tampered_one_or_another_key_is_refused() {
        let (directory, library, _bytes) = one_library();
        let (pair, key) = publisher();
        sign(&pair, &library);
        let policy = |key: PublisherKey| {
            PluginPolicy::new(Some(
                PinSet::new().library(LibraryPin::signed_by(file_name(), key)),
            ))
        };
        let scan = |key| policy(key).scan(&[directory.path().to_path_buf()]);

        let plugins = scan(key);
        assert!(has_roles(&plugins), "{:?}", plugins.scan_summary());
        assert_eq!(
            plugins.scan_summary().checked[0].verdict,
            format!("accepted: publisher {key}")
        );
        // A loaded library is held (on Windows, unwritable) for the life of the process, so the
        // tampered one is another copy, under the first one's signature.
        let (changed, changed_library, _) = one_library();
        let signature = |library: &Path| {
            let mut signature = library.as_os_str().to_owned();
            signature.push(".sig");
            PathBuf::from(signature)
        };
        std::fs::copy(signature(&library), signature(&changed_library)).unwrap();
        tamper(&changed_library);

        let (_, stranger) = publisher();
        let plugins = scan(stranger);
        assert!(!has_roles(&plugins));
        assert!(
            plugins.scan_summary().refused[0].contains(&format!(
                "publisher {stranger}: the signature does not verify"
            )),
            "{:?}",
            plugins.scan_summary()
        );

        let plugins = policy(key).scan(&[changed.path().to_path_buf()]);
        assert!(!has_roles(&plugins));
        assert!(
            plugins.scan_summary().refused[0]
                .contains(&format!("publisher {key}: the signature does not verify")),
            "{:?}",
            plugins.scan_summary()
        );
    }

    /// Bytes that still load as the roles plugin and hash differently: a rebuild, to a pin set.
    fn rebuilt(bytes: &[u8]) -> Vec<u8> {
        let mut rebuilt = bytes.to_vec();
        rebuilt.extend_from_slice(b"rebuilt");
        rebuilt
    }

    /// A fresh directory holding `bytes` as `roles.EXT`.
    fn holding(bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let directory = scratch();
        let library = directory.path().join(file_name());
        std::fs::write(&library, bytes).unwrap();
        (directory, library)
    }

    fn digest_policy(bytes: &[u8]) -> PluginPolicy {
        PluginPolicy::new(Some(
            PinSet::new().library(LibraryPin::digest(file_name(), library_pin(bytes))),
        ))
    }

    #[test]
    fn a_library_strict_does_not_load_is_found_with_what_a_person_needs_to_approve_it() {
        let (directory, library, bytes) = one_library();
        let digest = library_pin(&bytes).to_string();
        let pins = |entries: Vec<LibraryPin>| {
            let policy = entries.into_iter().fold(PinSet::new(), PinSet::library);
            PluginPolicy::new(Some(policy))
        };
        let (pair, key) = publisher();
        let elsewhere = LibraryPin::signed_by(format!("other.{DLL_EXTENSION}"), key);
        let scan = |policy: &PluginPolicy| {
            policy
                .scan(&[directory.path().to_path_buf()])
                .scan_summary()
                .clone()
        };

        // Named by no record: found, its kinds read as data, and nobody recognised as signer.
        let summary = scan(&pins(vec![elsewhere.clone()]));
        assert_eq!(summary.found.len(), 1, "{summary:?}");
        let found = &summary.found[0];
        assert_eq!(found.file, file_name());
        assert_eq!(found.digest, digest);
        assert_eq!(found.verdict, "unpinned");
        assert!(!found.kinds.is_empty() && !found.signed && found.publisher.is_none());

        // Signed by a key the records name for another file: the key is told.
        sign(&pair, &library);
        let summary = scan(&pins(vec![elsewhere.clone()]));
        let found = &summary.found[0];
        assert!(found.signed);
        assert_eq!(found.publisher, Some(key.to_string()));

        // Signed by a key no record names: signed, publisher unknown.
        let (_, stranger) = publisher();
        let summary = scan(&pins(vec![LibraryPin::signed_by(
            format!("other.{DLL_EXTENSION}"),
            stranger,
        )]));
        assert!(summary.found[0].signed && summary.found[0].publisher.is_none());

        // A record names the file and not these bytes: found, with why.
        let summary = scan(&pins(vec![LibraryPin::digest(
            file_name(),
            library_pin(b"some other build"),
        )]));
        assert!(
            summary.found[0].verdict.starts_with("refused: expected "),
            "{summary:?}"
        );

        // Accepted: loaded, and not offered.
        let summary = scan(&digest_policy(&bytes));
        assert!(summary.found.is_empty(), "{summary:?}");

        // Under report it loads, so there is nothing to approve.
        let report = pins(vec![elsewhere])
            .into_builder()
            .profile(PluginProfile::Report)
            .build();
        assert!(scan(&report).found.is_empty());
    }

    #[test]
    fn a_publisher_entry_refuses_a_library_with_no_signature_under_strict() {
        let (directory, _library, _bytes) = one_library();
        let (_, key) = publisher();
        let policy = PluginPolicy::new(Some(
            PinSet::new().library(LibraryPin::signed_by(file_name(), key)),
        ));
        let plugins = policy.scan(&[directory.path().to_path_buf()]);
        assert!(!has_roles(&plugins));
        assert!(
            plugins.scan_summary().refused[0]
                .contains(&format!("no signature file {}.sig", file_name())),
            "{:?}",
            plugins.scan_summary()
        );
    }

    #[test]
    fn a_rebuilt_library_loads_under_the_same_publisher_entry_and_both_refuses_it() {
        let (first, library, bytes) = one_library();
        let (pair, key) = publisher();
        sign(&pair, &library);
        let new = rebuilt(&bytes);
        let (second, new_library) = holding(&new);
        sign(&pair, &new_library);
        let scan = |directory: &Path, entry: LibraryPin| {
            let pins = PinSet::new().library(entry);
            PluginPolicy::new(Some(pins)).scan(&[directory.to_path_buf()])
        };
        let entry = LibraryPin::signed_by(file_name(), key);

        let plugins = scan(first.path(), entry.clone());
        assert!(has_roles(&plugins), "{:?}", plugins.scan_summary());
        let plugins = scan(second.path(), entry);
        assert!(has_roles(&plugins), "{:?}", plugins.scan_summary());
        assert_eq!(
            plugins.scan_summary().checked[0].digest,
            library_pin(&new).to_string()
        );

        // Asked for both, the same key's signature does not stand in for the pinned bytes.
        let both = LibraryPin::digest(file_name(), library_pin(&bytes))
            .publisher(key)
            .requiring_both();
        let plugins = scan(first.path(), both.clone());
        assert!(has_roles(&plugins), "{:?}", plugins.scan_summary());
        assert!(
            plugins.scan_summary().checked[0]
                .verdict
                .contains(" and publisher "),
            "{:?}",
            plugins.scan_summary()
        );
        assert!(plugins.scan_summary().notices.is_empty());
        let plugins = scan(second.path(), both);
        assert!(!has_roles(&plugins));
        assert!(
            plugins.scan_summary().refused[0].contains(&format!(
                "expected {}, found {}",
                library_pin(&bytes),
                library_pin(&new)
            )),
            "{:?}",
            plugins.scan_summary()
        );
    }

    #[test]
    fn check_libraries_says_what_a_strict_scan_would_and_writes_nothing() {
        let (directory, library, bytes) = one_library();
        let pins = PinSet::new().library(LibraryPin::digest(file_name(), library_pin(&bytes)));
        let summary = check_libraries(&[directory.path().to_path_buf()], &pins);
        assert_eq!(summary.profile, "strict");
        assert_eq!(summary.checked.len(), 1, "{summary:?}");
        assert!(summary.checked[0].verdict.starts_with("accepted: pin "));
        assert!(summary.loaded.is_empty() && summary.refused.is_empty());

        let summary = check_libraries(&[library], &PinSet::new());
        assert_eq!(summary.checked[0].verdict, "unpinned");
        assert!(summary.refused[0].contains("is not pinned"), "{summary:?}");
    }

    #[test]
    fn a_generated_key_refuses_to_overwrite_and_reads_back_as_the_same_key() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("publisher.key");
        let made = PublisherSigner::generate(&path).unwrap();
        let written = std::fs::read(&path).unwrap();
        assert_eq!(
            PublisherSigner::read(&path).unwrap().public_key(),
            made.public_key()
        );
        assert_eq!(
            PublisherSigner::generate(&path).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&path).unwrap(), written, "left as it was");
        assert!(!format!("{made:?}").contains(&format!("{written:?}")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn what_a_signer_signs_is_what_the_verifier_accepts_and_only_for_that_name() {
        let (directory, library, _bytes) = one_library();
        let key_dir = tempfile::tempdir().unwrap();
        let signer = PublisherSigner::generate(&key_dir.path().join("publisher.key")).unwrap();
        let written = signer.sign(&library).unwrap();
        assert_eq!(
            written,
            directory.path().join(format!("{}.sig", file_name()))
        );
        assert_eq!(std::fs::read(&written).unwrap().len(), 64);

        let pins = PinSet::new().library(LibraryPin::signed_by(file_name(), signer.public_key()));
        let plugins = PluginPolicy::new(Some(pins)).scan(&[directory.path().to_path_buf()]);
        assert!(has_roles(&plugins), "{:?}", plugins.scan_summary());

        let not_a_library = library.with_file_name("notes.txt");
        std::fs::write(&not_a_library, "text").unwrap();
        assert!(signer.sign(&not_a_library).is_err());
        assert!(!library.with_file_name("notes.txt.sig").exists());
    }

    #[test]
    fn a_named_pin_set_must_exist_and_only_the_default_may_be_missing() {
        let directory = scratch();
        let missing = directory.path().join("plugins.toml");
        let error = PluginPolicy::load(Some(&missing), None, None).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(error.to_string().contains("plugins.toml"), "{error}");
        let policy = PluginPolicy::load(None, Some(&missing), None).unwrap();
        assert_eq!(policy.profile(), PluginProfile::Report);

        std::fs::write(&missing, "").unwrap();
        let policy = PluginPolicy::load(Some(&missing), None, None).unwrap();
        assert_eq!(policy.profile(), PluginProfile::Strict);
        std::fs::write(&missing, "[[library]]\nfile = \"a.so\"\n").unwrap();
        assert!(PluginPolicy::load(None, Some(&missing), None).is_err());
    }

    #[test]
    fn a_pin_set_named_with_pins_may_be_json_or_yaml() {
        let directory = scratch();
        let pin = format!("sha256:{}", "0".repeat(64));
        for (name, text) in [
            (
                "plugins.json",
                format!(r#"{{"library":[{{"file":"a.so","pin":"{pin}"}}]}}"#),
            ),
            (
                "plugins.yaml",
                format!("library:\n  - file: a.so\n    pin: {pin}\n"),
            ),
        ] {
            let path = directory.path().join(name);
            std::fs::write(&path, text).unwrap();
            let policy = PluginPolicy::load(Some(&path), None, None).unwrap();
            assert_eq!(policy.profile(), PluginProfile::Strict, "{name}");
            assert_eq!(policy.pins().libraries.len(), 1, "{name}");
        }
        let broken = directory.path().join("broken.json");
        std::fs::write(&broken, r#"{"library":[{"file":"a.so"}]}"#).unwrap();
        let error = PluginPolicy::load(Some(&broken), None, None).unwrap_err();
        assert!(error.to_string().contains("broken.json"), "{error}");
    }

    #[test]
    fn pin_entry_prints_the_sha256_pin_of_a_provider_library() {
        let (_directory, library, bytes) = one_library();
        let entry = pin_entry(&library).unwrap();
        assert_eq!(entry.file, file_name());
        assert_eq!(entry.pin, Some(library_pin(&bytes)));
        let text = crate::bootstrap::format::to_string(
            crate::bootstrap::format::Format::Toml,
            &PinSet::new().library(entry),
        )
        .unwrap();
        assert!(text.contains("[[library]]"), "{text}");
        assert!(
            PinSet::read(Path::new("plugins.toml"), &text).is_ok(),
            "what it prints reads back: {text}"
        );
        let not_a_library = library.with_file_name("notes.txt");
        std::fs::write(&not_a_library, "text").unwrap();
        assert!(pin_entry(&not_a_library).is_err());
    }

    #[test]
    fn the_roles_plugin_takes_scope_kinds_from_its_config_and_refuses_others() {
        use crate::{AuthorizationRequest, Person};

        let plugins = shared_plugins();
        let policy = |scope: &str| {
            object(vec![
                ("scope_kinds", list(vec![text("operation")])),
                (
                    "roles",
                    list(vec![object(vec![
                        ("name", text("viewer")),
                        ("actions", list(vec![text("mission.read")])),
                    ])]),
                ),
                (
                    "rules",
                    list(vec![object(vec![
                        ("subject", text("account:007")),
                        ("scope", text(scope)),
                        ("role", text("viewer")),
                    ])]),
                ),
            ])
        };
        let authorizer = plugins
            .authorizer("coqui_roles", Some(&policy("operation:G")))
            .unwrap();
        let decision = authorizer
            .authorize(AuthorizationRequest {
                person: Person {
                    id: "person-007".to_owned(),
                    name: "007".to_owned(),
                    ..Person::default()
                },
                action: "mission.read".to_owned(),
                resource: "operation:G".to_owned(),
                ancestors: Vec::new(),
            })
            .unwrap();
        assert!(decision.allowed);
        assert!(matches!(
            plugins.authorizer("coqui_roles", Some(&policy("universe:all"))),
            Err(PluginBuildError::InvalidConfiguration { .. })
        ));
    }

    #[test]
    fn terminal_offers_say_which_providers_give_a_terminal() {
        let plugins = testing::terminal_choice(true);
        let mut offers = plugins.terminal_offers();
        offers.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(
            offers,
            [
                TerminalOffer {
                    id: "pipe".to_owned(),
                    tty: false
                },
                TerminalOffer {
                    id: "pty".to_owned(),
                    tty: true
                },
            ]
        );
    }

    /// A package is told which handlers it holds no terminal for, so that a missing `pty` or
    /// `pipe` library is found when it is laid out and not by the first Run.
    #[test]
    fn a_handler_with_no_terminal_that_suits_it_is_named() {
        let both = testing::terminal_choice(true);
        assert_eq!(both.handlers_without_a_terminal(), vec![]);
        let pty_only = testing::terminal_choice(false);
        assert_eq!(
            pty_only.handlers_without_a_terminal(),
            vec![("json-agent".to_owned(), HarnessStdio::Json)]
        );
        let pipe_only = testing::terminal_choice_pipe_only();
        assert_eq!(
            pipe_only.handlers_without_a_terminal(),
            vec![("tty-agent".to_owned(), HarnessStdio::Terminal)],
            "a harness that wants a terminal is not given one that has none"
        );
    }

    /// The handler declares what its harness needs; the provider is chosen to suit it.
    #[test]
    fn a_handler_declares_its_stdio_and_gets_a_terminal_that_suits_it() {
        let both = testing::terminal_choice(true);
        let json = both.handler("json-agent", None).unwrap().stdio().unwrap();
        let interactive = both.handler("tty-agent", None).unwrap().stdio().unwrap();
        assert_eq!(
            (json, interactive),
            (HarnessStdio::Json, HarnessStdio::Terminal)
        );
        assert_eq!(both.choose_terminal(json, None).unwrap(), "pipe");
        assert_eq!(both.choose_terminal(interactive, None).unwrap(), "pty");
        assert_eq!(
            both.choose_terminal(json, Some("pty")),
            Err(TerminalRefusal::PinnedHasTerminal {
                provider: "pty".to_owned()
            })
        );

        let pty_only = testing::terminal_choice(false);
        assert_eq!(
            pty_only.choose_terminal(json, None),
            Err(TerminalRefusal::NoPipe)
        );
        assert_eq!(pty_only.choose_terminal(interactive, None).unwrap(), "pty");
        assert_eq!(
            pty_only.choose_terminal(json, Some("pty")),
            Err(TerminalRefusal::PinnedHasTerminal {
                provider: "pty".to_owned()
            }),
            "a pinned provider is asked whether it gives a terminal"
        );
        assert_eq!(
            pty_only.choose_terminal(json, Some("absent")).unwrap(),
            "absent",
            "one that does not build is left to the construction to report"
        );
    }
}

/// Terminal providers `pty` and `pipe`, and a JSON and an interactive handler, for the tests of
/// how a Station and a runner choose a terminal.
#[cfg(test)]
pub(crate) mod testing {
    use guatiao::Provider;
    use guatiao::library::{Object, ProviderError, Registry};

    use super::Plugins;
    use crate::directorates::q::terminal::{AgentTerminal, HarnessStdio, Terminal, TerminalRun};
    use crate::directorates::section_00::agent::{
        AgentHandler, AgentHandlerOffers, AgentResume, AgentStart,
    };
    use coqui_acp_provider::AgentSession;

    /// What the mock providers answer when asked to start anything: the choice comes before.
    pub(crate) const REFUSED_START: &str = "the mock provider starts nothing";

    fn refused() -> ProviderError {
        ProviderError::new(guatiao::Status::GUATIAO_ERR_INTERNAL, REFUSED_START)
    }

    #[derive(Default, Provider)]
    #[provider(Terminal, id = "pty", name = "Mock pty", crate = crate::guatiao)]
    pub(crate) struct MockPty;

    impl Terminal for MockPty {
        fn spawn(&self, _spec: &guatiao::Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
            Err(refused())
        }
    }

    #[derive(Default, Provider)]
    #[provider(Terminal, id = "pipe", name = "Mock pipe", crate = crate::guatiao)]
    pub(crate) struct MockPipe;

    impl Terminal for MockPipe {
        fn spawn(&self, _spec: &guatiao::Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
            Err(refused())
        }

        fn tty(&self) -> bool {
            false
        }
    }

    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "json-agent", name = "Mock JSON handler", crate = crate::guatiao)]
    pub(crate) struct MockJsonHandler;

    impl AgentHandler for MockJsonHandler {
        fn start(
            &self,
            _request: AgentStart,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Err(refused())
        }

        fn resume(
            &self,
            _request: AgentResume,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Err(refused())
        }

        fn stdio(&self) -> Result<HarnessStdio, ProviderError> {
            Ok(HarnessStdio::Json)
        }
    }

    impl AgentHandlerOffers for MockJsonHandler {}

    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "tty-agent", name = "Mock interactive handler", crate = crate::guatiao)]
    pub(crate) struct MockTtyHandler;

    impl AgentHandler for MockTtyHandler {
        fn start(
            &self,
            _request: AgentStart,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Err(refused())
        }

        fn resume(
            &self,
            _request: AgentResume,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Err(refused())
        }
    }

    impl AgentHandlerOffers for MockTtyHandler {}

    /// A handler whose Run says `hello`, answers each message with `echo:MESSAGE` and
    /// completes when told `finish`.
    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "stream-agent", name = "Mock streaming handler", crate = crate::guatiao)]
    pub(crate) struct MockStreamHandler;

    pub(crate) struct StreamRun {
        id: crate::RunId,
        events: std::sync::Mutex<std::collections::VecDeque<coqui_acp_provider::AgentEvent>>,
    }

    fn said(kind: &str, text: String) -> coqui_acp_provider::AgentEvent {
        coqui_acp_provider::AgentEvent {
            kind: kind.to_owned(),
            text: Some(text),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        }
    }

    impl StreamRun {
        fn new(id: &str, first: String) -> Self {
            Self {
                id: crate::RunId::try_new(id).unwrap(),
                events: std::sync::Mutex::new(std::collections::VecDeque::from([said(
                    "text", first,
                )])),
            }
        }
    }

    impl AgentHandler for MockStreamHandler {
        fn start(
            &self,
            request: AgentStart,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Ok(StreamRun::new("stream-run-1", format!("hello {}", request.prompt)).into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            Ok(StreamRun::new(request.run_id.as_str(), "resumed".to_owned()).into_object())
        }

        fn stdio(&self) -> Result<HarnessStdio, ProviderError> {
            Ok(HarnessStdio::Json)
        }
    }

    impl AgentHandlerOffers for MockStreamHandler {}

    impl AgentSession for StreamRun {
        fn session_id(&self) -> Result<Option<String>, ProviderError> {
            Ok(Some(self.id.to_string()))
        }

        fn send_message(
            &self,
            message: coqui_acp_provider::AgentMessage,
        ) -> Result<(), ProviderError> {
            let event = if message.text == "finish" {
                said("completed", "finished".to_owned())
            } else {
                said("text", format!("echo:{}", message.text))
            };
            self.events.lock().unwrap().push_back(event);
            Ok(())
        }

        fn next_event(
            &self,
            timeout_ms: i64,
        ) -> Result<Option<coqui_acp_provider::AgentEvent>, ProviderError> {
            let next = self.events.lock().unwrap().pop_front();
            if next.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(
                    timeout_ms.clamp(0, 10) as u64
                ));
            }
            Ok(next)
        }

        fn interrupt(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        fn close(&self) -> Result<(), ProviderError> {
            Ok(())
        }
    }

    mod both {
        use super::*;

        crate::guatiao::local_providers!(
            id = "ai6-terminal-choice-both",
            version = "0.0.0",
            providers = [
                MockPty,
                MockPipe,
                MockJsonHandler,
                MockTtyHandler,
                MockStreamHandler
            ]
        );
    }

    mod pipe_only {
        use super::*;

        crate::guatiao::local_providers!(
            id = "ai6-terminal-choice-pipe",
            version = "0.0.0",
            providers = [MockPipe, MockJsonHandler, MockTtyHandler]
        );
    }

    mod pty_only {
        use super::*;

        crate::guatiao::local_providers!(
            id = "ai6-terminal-choice-pty",
            version = "0.0.0",
            providers = [MockPty, MockJsonHandler, MockTtyHandler]
        );
    }

    /// Both mock handlers, with `pipe` and no `pty`.
    pub(crate) fn terminal_choice_pipe_only() -> Plugins {
        let mut registry = Registry::new("ai6-terminal-choice", env!("CARGO_PKG_VERSION"));
        registry
            .register_local("ai6-terminal-choice-pipe", pipe_only::library)
            .expect("mock providers should register");
        Plugins::from_registry(registry)
    }

    /// Both mock handlers, with `pty` and, when `with_pipe`, `pipe`.
    pub(crate) fn terminal_choice(with_pipe: bool) -> Plugins {
        let mut registry = Registry::new("ai6-terminal-choice", env!("CARGO_PKG_VERSION"));
        let registered = if with_pipe {
            registry
                .register_local("ai6-terminal-choice-both", both::library)
                .map(drop)
        } else {
            registry
                .register_local("ai6-terminal-choice-pty", pty_only::library)
                .map(drop)
        };
        registered.expect("mock providers should register");
        Plugins::from_registry(registry)
    }
}
