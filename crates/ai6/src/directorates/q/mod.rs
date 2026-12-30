//! Q Branch execution resources: validated loadouts, secret leases and terminals.

pub(crate) mod harness_accounts;
mod mcp;
pub(crate) mod pool_pick;
mod pools;
mod sandbox;
mod secrets;

pub mod ephemeral;
#[cfg(feature = "daemon")]
pub(crate) mod guacara;
pub mod host;
pub mod inline_seal;
pub mod loadout_check;
#[cfg(feature = "daemon")]
pub(crate) mod loadout_migration;
#[cfg(feature = "daemon")]
pub mod login_admin;
pub mod login_standing;
#[cfg(feature = "daemon")]
pub mod logins;
pub mod mcp_listing;
pub mod moving;
pub mod outbound;
pub mod overlays;
#[cfg(feature = "daemon")]
pub mod pool_draft;
pub mod provision;
pub mod safehouse;
#[cfg(feature = "daemon")]
pub mod sealing;
pub mod secret_kind;
pub mod secret_use;
#[cfg(feature = "daemon")]
pub mod sign_in;
pub mod terminal;
pub mod transport;
pub mod usage_standing;

pub use harness_accounts::CREDENTIAL_VARIABLES;
#[cfg(feature = "daemon")]
pub(crate) use pools::LEGACY_AUTH_TOKEN;
#[cfg(feature = "daemon")]
pub(crate) use pools::plain_http_beyond_loopback;
pub use pools::{
    Account, AccountKind, AccountLogin, AccountPool, CLAUDE_LOGIN_FILE, CODEX_LOGIN_FILE,
    CommandLogin, CredentialsSource, OneOrInOrder, PoolChoice, PoolStrategy, ProvidedAccount,
    RouteStanding, SIGN_IN_FILE, check_strategies, choose_pools, choose_route, default_provider_of,
    is_default_provider, legacy_credential_keys,
};
pub(crate) use pools::{
    GATEWAY_KIND, harness_kinds, provider_for, provider_kind, provider_settings,
};
pub use sandbox::{SandboxError, SandboxRequest};
pub use secret_kind::{
    SecretFields, SecretKeeper, SecretProvider, SecretProviderOffers, SecretProviderWrapper,
    SecretSource,
};
#[cfg(feature = "daemon")]
pub use secrets::migrate::{CHECK_LEASE, StationMover};
pub use secrets::{
    NamedSecretError, SecretBroker, SecretError, SecretLease, SecretLeaseRequest,
    SecretProviderLookup, SecretValue,
};

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::bootstrap::format::{Format, parse_as};
use crate::bounds::Limit;
use crate::directorates::m::config::ConfigLimits;
use guatiao::{Alloc, FromValue, Map, MapError, Schema, ToValue, TryAsRef, Value, ValueError};
use serde::{Deserialize, Serialize};

/// Stage at which a loadout operation failed.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QErrorKind {
    /// The configured path could not be read.
    Io,
    /// The document exceeded its size limit.
    TooLarge,
    /// The file did not contain valid UTF-8.
    InvalidUtf8,
    /// The document is not valid TOML.
    Parse,
    /// Parsed TOML violates the Q Branch schema or references.
    Schema,
}

/// A loadout read, parse or validation failure.
#[derive(Debug)]
pub struct QError {
    kind: QErrorKind,
    path: Option<PathBuf>,
    line: Option<usize>,
    column: Option<usize>,
    offset: Option<usize>,
    reason: Option<String>,
    source: Option<io::Error>,
}

impl QError {
    fn new(kind: QErrorKind, path: Option<PathBuf>) -> Self {
        Self {
            kind,
            path,
            line: None,
            column: None,
            offset: None,
            reason: None,
            source: None,
        }
    }

    fn because(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// What is wrong, when the check can say without echoing the input: a pool or account
    /// name and the setting at fault.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    fn at(mut self, source: &str, offset: usize) -> Self {
        let mut offset = offset.min(source.len());
        while !source.is_char_boundary(offset) {
            offset -= 1;
        }
        let prefix = &source[..offset];
        self.line = Some(prefix.bytes().filter(|byte| *byte == b'\n').count() + 1);
        self.column = Some(
            prefix
                .rsplit('\n')
                .next()
                .map_or(1, |line| line.chars().count() + 1),
        );
        self.offset = Some(offset);
        self
    }

    fn with_source(mut self, source: io::Error) -> Self {
        self.source = Some(source);
        self
    }

    /// Returns the stage that failed.
    pub const fn kind(&self) -> QErrorKind {
        self.kind
    }

    /// Returns the configured file path, when loading from disk.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Returns the one-based line, when the parser supplied a source position.
    pub const fn line(&self) -> Option<usize> {
        self.line
    }

    /// Returns the one-based column, when the parser supplied a source position.
    pub const fn column(&self) -> Option<usize> {
        self.column
    }

    /// Returns the zero-based byte offset, when the input encoding supplied one.
    pub const fn offset(&self) -> Option<usize> {
        self.offset
    }
}

impl std::fmt::Display for QError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            QErrorKind::Io => write!(f, "could not read Q Branch loadout")?,
            QErrorKind::TooLarge => write!(f, "Q Branch loadout exceeds its size limit")?,
            QErrorKind::InvalidUtf8 => write!(f, "Q Branch loadout is not valid UTF-8")?,
            QErrorKind::Parse => write!(f, "invalid Q Branch TOML")?,
            QErrorKind::Schema => write!(f, "invalid Q Branch loadout schema")?,
        }
        if let Some(path) = &self.path {
            write!(f, " at {}", path.display())?;
        }
        if let (Some(line), Some(column)) = (self.line, self.column) {
            write!(f, ":{line}:{column}")?;
        }
        if let Some(reason) = &self.reason {
            write!(f, ": {reason}")?;
        }
        Ok(())
    }
}

impl std::error::Error for QError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_ref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}

/// Values a Run is given in its environment that are no secret: `env` on a record that
/// says how a Run runs. Anyone who can read that record reads them, and exposure does not
/// take them away; [`LoadoutCatalog::check_run_env`] keeps a credential's variables out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, ToValue, FromValue, Schema)]
#[serde(transparent)]
#[map(crate = ::guatiao, transparent)]
pub struct RunEnv(BTreeMap<String, String>);

impl From<BTreeMap<String, String>> for RunEnv {
    fn from(values: BTreeMap<String, String>) -> Self {
        Self(values)
    }
}

impl RunEnv {
    /// The values by variable name.
    pub fn values(&self) -> &BTreeMap<String, String> {
        &self.0
    }

    /// Why an `env` on a roster record cannot be set: a name that is no variable, AI6's own or a
    /// provider credential's ([`CREDENTIAL_VARIABLES`]). The catalog's own variables are checked
    /// when a Station has one ([`LoadoutCatalog::check_run_env`]).
    pub(crate) fn check_on_roster(&self) -> Result<(), String> {
        self.check(&CREDENTIAL_VARIABLES, Limit::UNBOUNDED)
    }

    /// Why a name or value cannot be set, ignoring case in `taken` as Windows does.
    fn check(&self, taken: &[String], chars: Limit) -> Result<(), String> {
        for (name, value) in &self.0 {
            if !agentic_host_child::posix::is_name(name) {
                return Err(format!("env {name:?} is not a variable name"));
            }
            if value.chars().any(char::is_control) || !chars.allows(value.chars().count()) {
                return Err(format!(
                    "the value of env {name} has a control character or is over {chars} characters \
                     (`[provider] loadout_value_chars`)"
                ));
            }
            let upper = name.to_ascii_uppercase();
            if upper.starts_with("AI6_") {
                return Err(format!("env {name} is one of AI6's own variables"));
            }
            if taken
                .iter()
                .any(|variable| variable.eq_ignore_ascii_case(name))
            {
                return Err(format!(
                    "env {name} is a credential's variable: a value here is shown to anyone who \
                     reads the record, so a credential belongs in a [secret.<name>]"
                ));
            }
        }
        Ok(())
    }
}

/// Whether `listed`, Operation IDs that each cover the Operations under them, covers `operation`,
/// whose ancestors are `lineage`.
fn covers(listed: &[String], operation: &str, lineage: &[String]) -> bool {
    listed
        .iter()
        .any(|listed| listed == operation || lineage.contains(listed))
}

/// One catalog entry: a purpose-named bundle of sandbox, MCP servers, overlays and secret
/// references that a Mission names and its Runs are handed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loadout {
    id: String,
    /// The catalog entries it is made of, in the order combined: itself alone for an entry.
    parts: Vec<String>,
    /// What names its secrets when it is no catalog entry.
    names: Named,
    description: Option<String>,
    /// Where it is open to whoever may create a Mission; nowhere when empty.
    operations: Vec<String>,
    sandbox: Option<String>,
    mcp: Vec<String>,
    overlays: Vec<String>,
    secrets: Vec<String>,
    accept: Vec<String>,
    env: RunEnv,
    operation_env: BTreeMap<String, RunEnv>,
    /// The values of its variables that say where requests go and that a person with the right to the secrets saved.
    reviewed: BTreeSet<(String, String)>,
}

/// The record that names the secrets of a [`Loadout`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Named {
    /// The catalog entries the loadout is made of.
    #[default]
    Entries,
    /// An account of a pool, with each secret its settings name by the setting.
    Account {
        pool: String,
        account: String,
        settings: BTreeMap<String, String>,
    },
    /// A route of an Agent.
    Route(String),
}

impl Loadout {
    /// The variables this loadout adds only to Runs of `operation` or a descendant
    /// (`[loadout.<id>.operation.<id>] env`), the nearest Operation's over its ancestors'.
    pub fn env_in(&self, operation: Option<&str>, lineage: &[String]) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        let Some(operation) = operation else {
            return found;
        };
        for ancestor in lineage.iter().rev().map(String::as_str).chain([operation]) {
            if let Some(env) = self.operation_env.get(ancestor) {
                found.extend(
                    env.values()
                        .iter()
                        .map(|(name, value)| (name.clone(), value.clone())),
                );
            }
        }
        found
    }

    /// The catalog ID the entry is declared under (`[loadout.<id>]`).
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The catalog entries it is made of, in the order combined; itself alone for an entry.
    pub fn parts(&self) -> &[String] {
        &self.parts
    }

    /// What the entry is for, as whoever may name it reads it.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// The Operations it is open to, each covering its descendants: whoever may create a Mission
    /// there may name it without reading what it holds. Empty is none, unlike a
    /// [secret's](SecretDefinition::operations).
    pub fn operations(&self) -> &[String] {
        &self.operations
    }

    /// Whether it is open to `operation`, whose ancestors are `lineage`.
    pub fn is_open_to(&self, operation: &str, lineage: &[String]) -> bool {
        covers(&self.operations, operation, lineage)
    }

    /// Returns the optional sandbox profile name.
    pub fn sandbox_name(&self) -> Option<&str> {
        self.sandbox.as_deref()
    }

    /// Returns MCP server names in the order declared by this loadout.
    pub fn mcp_names(&self) -> &[String] {
        &self.mcp
    }

    /// The overlays it issues, by `[overlay.<name>]` name, in the order declared; a Run
    /// gets them with its Operation's in composition order ([`overlays::issue_overlays`]).
    pub fn overlay_names(&self) -> &[String] {
        &self.overlays
    }

    /// The parts of its Runs' loadout a handler may leave unenforced:
    /// values of [`ACCEPTABLE`](crate::directorates::section_00::loadout::ACCEPTABLE).
    pub fn accepted(&self) -> &[String] {
        &self.accept
    }

    /// Returns secret reference names, never their values.
    pub fn secret_names(&self) -> &[String] {
        &self.secrets
    }

    /// The values a Run of this Agent is given that are no secret.
    pub fn env(&self) -> &RunEnv {
        &self.env
    }

    /// The variables that say where requests go ([`moving`]), with the values a person with the right to the secrets
    /// has saved here.
    #[cfg_attr(not(feature = "daemon"), allow(dead_code))]
    pub(crate) fn reviewed(&self) -> &BTreeSet<(String, String)> {
        &self.reviewed
    }

    /// Whether it gives the variable `name` the value `value`, in every Operation or in one.
    #[cfg_attr(not(feature = "daemon"), allow(dead_code))]
    pub(crate) fn sets(&self, name: &str, value: &str) -> bool {
        std::iter::once(&self.env)
            .chain(self.operation_env.values())
            .any(|env| env.values().get(name).is_some_and(|held| held == value))
    }

    /// The loadout that declares only a pool account's secret, so a broker leases it and
    /// nothing else; `None` for an account that reads no secret.
    ///
    /// An account of a kind a provider defines declares the secret of every credential it names; one that names none
    /// reads the secret [`Account::secret_name`] gives.
    pub fn for_account(pool: &AccountPool, account: &Account) -> Option<Self> {
        let secrets: Vec<String> = account
            .secret_names()
            .into_iter()
            .map(str::to_owned)
            .collect();
        (!secrets.is_empty()).then(|| Self::for_secrets(pool, account, secrets))
    }

    /// The loadout that declares exactly `secrets` for a pool account, for a Station that has settled which of an
    /// account's credentials come from a secret.
    pub fn for_secrets(pool: &AccountPool, account: &Account, secrets: Vec<String>) -> Self {
        Self {
            id: format!("pool:{}/{}", pool.id(), account.name()),
            parts: vec![format!("pool:{}/{}", pool.id(), account.name())],
            names: Named::Account {
                pool: pool.id().to_owned(),
                account: account.name().to_owned(),
                settings: account
                    .provided()
                    .map(|provided| provided.credential_secrets().clone())
                    .unwrap_or_default(),
            },
            description: None,
            operations: Vec::new(),
            sandbox: None,
            mcp: Vec::new(),
            overlays: Vec::new(),
            secrets,
            accept: Vec::new(),
            env: RunEnv::default(),
            operation_env: BTreeMap::new(),
            reviewed: BTreeSet::new(),
        }
    }

    /// The loadout that declares only the secrets a route of `agent` names, so a broker leases
    /// them and nothing else.
    pub fn for_route(agent: &str, secrets: &[String]) -> Self {
        Self {
            id: format!("route:{agent}"),
            parts: vec![format!("route:{agent}")],
            names: Named::Route(agent.to_owned()),
            description: None,
            operations: Vec::new(),
            sandbox: None,
            mcp: Vec::new(),
            overlays: Vec::new(),
            secrets: secrets.to_vec(),
            accept: Vec::new(),
            env: RunEnv::default(),
            operation_env: BTreeMap::new(),
            reviewed: BTreeSet::new(),
        }
    }
}

/// An inert sandbox policy; it does not resolve paths or run a sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxProfile {
    name: String,
    backend: String,
    read_write: Vec<String>,
    read_only: Vec<String>,
    network: Vec<String>,
}

impl SandboxProfile {
    /// Returns the profile name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the sandbox backend identifier.
    pub fn backend(&self) -> &str {
        &self.backend
    }

    /// Returns writable mount declarations in source order.
    pub fn read_write(&self) -> &[String] {
        &self.read_write
    }

    /// Returns read-only mount declarations in source order.
    pub fn read_only(&self) -> &[String] {
        &self.read_only
    }

    /// Returns network declarations in source order.
    pub fn network(&self) -> &[String] {
        &self.network
    }
}

/// An MCP server command vector from trusted configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    name: String,
    command: Vec<String>,
    deny: Vec<String>,
    optional: bool,
}

impl McpServer {
    /// Whether a Run may go on when the harness does not attach this server.
    pub fn optional(&self) -> bool {
        self.optional
    }

    /// Returns the server name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the executable and arguments without interpreting them.
    pub fn command(&self) -> &[String] {
        &self.command
    }

    /// Returns tool names the host should deny.
    pub fn deny(&self) -> &[String] {
        &self.deny
    }
}

/// How a loadout secret reaches a Run: `[secret.<name>]`.
///
/// Every key has a default, so a secret a loadout names needs no table of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretDefinition {
    name: String,
    env: String,
    green_ink: bool,
    kinds: Vec<String>,
    targets: Vec<String>,
    operations: Vec<String>,
    source: SecretSource,
    /// Who may be given it, when it was moved out of another record.
    moved: Option<secret_use::MovedValue>,
}

impl SecretDefinition {
    /// The definition every key at its default: the Run variable is the name in upper
    /// case with `-` and `.` as `_`, read on the Station by the `file` provider from the file
    /// `<name>` in its secrets directory.
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        let env: String = name
            .chars()
            .map(|c| match c {
                '-' | '.' => '_',
                other => other.to_ascii_uppercase(),
            })
            .collect();
        Self {
            source: SecretSource::new("file", &name),
            name,
            env,
            green_ink: false,
            kinds: Vec::new(),
            targets: Vec::new(),
            operations: Vec::new(),
            moved: None,
        }
    }

    /// The Operations whose Runs may be leased it, each covering its descendants; empty is every
    /// Operation, which a policy reports (`facts.secrets.served_to_every_operation`).
    pub fn operations(&self) -> &[String] {
        &self.operations
    }

    /// Whether a Run of `operation`, whose ancestors are `lineage`, may be leased it.
    pub fn serves(&self, operation: Option<&str>, lineage: &[String]) -> bool {
        self.operations.is_empty()
            || operation.is_some_and(|operation| covers(&self.operations, operation, lineage))
    }

    /// Whether `user` may be given it: anybody whose record names it, but a credential moved out of an account
    /// pool, which serves the setting it came from and the places a person with the right to it named it at.
    pub fn given_to(&self, user: secret_use::SecretUser<'_>) -> bool {
        self.moved.as_ref().is_none_or(|moved| moved.serves(user))
    }

    /// Whether it is a credential that was typed into the record `key` of `family` and moved out of it.
    #[cfg_attr(
        not(feature = "daemon"),
        allow(dead_code, reason = "used only by the daemon")
    )]
    pub(crate) fn moved_out_of(
        &self,
        family: crate::directorates::m::config::ConfigRecord,
        key: &str,
    ) -> bool {
        self.moved
            .as_ref()
            .and_then(|moved| moved.from.as_ref())
            .is_some_and(|place| place.record == family && place.key == key)
    }

    /// The secret's name in loadouts.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The environment variable a Run sees it in.
    pub fn env(&self) -> &str {
        &self.env
    }

    /// Whether it is leased only while the Mission holds a live green ink approval.
    pub fn green_ink(&self) -> bool {
        self.green_ink
    }

    /// The approval kinds that unlock a green ink secret; empty means any.
    pub fn kinds(&self) -> &[String] {
        &self.kinds
    }

    /// Globs an approval's target must match to unlock a green ink secret (as a class
    /// authorisation's `target_pattern` matches); empty means any target.
    pub fn targets(&self) -> &[String] {
        &self.targets
    }

    /// Whether an approval of `kind` on `target` unlocks this secret.
    pub fn unlocked_by(&self, kind: &str, target: &str) -> bool {
        (self.kinds.is_empty() || self.kinds.iter().any(|listed| listed == kind))
            && (self.targets.is_empty()
                || self.targets.iter().any(|pattern| {
                    globset::Glob::new(pattern)
                        .is_ok_and(|glob| glob.compile_matcher().is_match(target))
                }))
    }

    /// Where it is read: a provider or instance, its key there, and that provider's fields.
    pub fn source(&self) -> &SecretSource {
        &self.source
    }
}

/// A configured secret provider: `[secret_provider.<name>]`, a loaded provider and the settings
/// it is built with, so many secrets share one connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretInstance {
    name: String,
    provider: String,
    asks_this_machine: bool,
    settings: SecretFields,
}

impl SecretInstance {
    /// The instance's name, which secrets give as their `provider`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The loaded provider it is built from.
    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// Whether a provider that asks another machine may ask the Guácara on this one when its settings name no address.
    pub fn asks_this_machine(&self) -> bool {
        self.asks_this_machine
    }

    /// Its settings, the provider's `config`; a credential among them is a secret reference.
    pub fn settings(&self) -> &SecretFields {
        &self.settings
    }
}

/// Validated loadouts, the named policies and overlays they reference, and the account pools.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadoutCatalog {
    loadouts: BTreeMap<String, Loadout>,
    sandboxes: BTreeMap<String, SandboxProfile>,
    servers: BTreeMap<String, McpServer>,
    overlays: BTreeMap<String, overlays::OverlayRecord>,
    secrets: BTreeMap<String, SecretDefinition>,
    instances: BTreeMap<String, SecretInstance>,
    pools: BTreeMap<String, AccountPool>,
    #[cfg(test)]
    default_provider: Option<String>,
}

impl LoadoutCatalog {
    /// The `[secret_provider.<name>]` instances by name.
    pub fn secret_providers(&self) -> &BTreeMap<String, SecretInstance> {
        &self.instances
    }

    /// The loaded provider a secret's `provider` comes down to: an instance's provider, or the
    /// name itself.
    pub fn provider_of<'a>(&'a self, provider: &'a str) -> &'a str {
        self.instances
            .get(provider)
            .map_or(provider, |instance| instance.provider.as_str())
    }

    /// Refuses an `env` table a Run could not be given beside this catalog: a name that is a
    /// provider credential's ([`CREDENTIAL_VARIABLES`]), a secret's or a pool account's variable,
    /// or AI6's own. Case is ignored, as Windows ignores it.
    ///
    /// # Errors
    ///
    /// Why, naming the variable and never its value.
    pub fn check_run_env(&self, env: &RunEnv, chars: Limit) -> Result<(), String> {
        let mut taken: Vec<String> = CREDENTIAL_VARIABLES.clone();
        taken.extend(self.secrets().iter().map(|secret| secret.env().to_owned()));
        for pool in self.pools.values() {
            taken.extend(
                pool.accounts()
                    .filter_map(|account| account.variable(pool.handler())),
            );
        }
        env.check(&taken, chars)
    }

    /// The account pools in ID order.
    pub fn pools(&self) -> impl Iterator<Item = &AccountPool> {
        self.pools.values()
    }

    /// The pool `id`.
    pub fn pool(&self, id: &str) -> Option<&AccountPool> {
        self.pools.get(id)
    }

    /// Reads and validates a UTF-8 loadout file within `limits`, in the format its extension
    /// names (`cfg`, `toml`, `json`, `yaml`, `yml`).
    pub fn load(path: impl AsRef<Path>, limits: &ConfigLimits) -> Result<Self, QError> {
        let path = path.as_ref();
        let format = Format::for_path(path)
            .map_err(|_| QError::new(QErrorKind::Parse, Some(path.to_path_buf())))?;
        let mut file = File::open(path).map_err(|error| {
            QError::new(QErrorKind::Io, Some(path.to_path_buf())).with_source(error)
        })?;
        let mut bytes = Vec::new();
        let most = limits
            .loadout_bytes
            .get()
            .map_or(u64::MAX, |bytes| bytes.saturating_add(1));
        file.by_ref()
            .take(most)
            .read_to_end(&mut bytes)
            .map_err(|error| {
                QError::new(QErrorKind::Io, Some(path.to_path_buf())).with_source(error)
            })?;
        if !limits.loadout_bytes.allows(bytes.len()) {
            return Err(too_large(Some(path.to_path_buf()), limits));
        }
        let text = std::str::from_utf8(&bytes).map_err(|error| {
            QError::new(QErrorKind::InvalidUtf8, Some(path.to_path_buf())).at(
                std::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or_default(),
                error.valid_up_to(),
            )
        })?;
        parse_document(format, text, Some(path.to_path_buf()), limits)
    }

    /// Parses `text` written in `format` within `limits`, without reading files, expanding
    /// environment or executing commands.
    ///
    /// # Errors
    ///
    /// A [`QError`] naming why the document is refused.
    pub fn parse(format: Format, text: &str, limits: &ConfigLimits) -> Result<Self, QError> {
        parse_document(format, text, None, limits)
    }

    /// [`parse`](Self::parse) within the default [`ConfigLimits`].
    ///
    /// # Errors
    ///
    /// A [`QError`] naming why the document is refused.
    pub fn from_text(format: Format, text: &str) -> Result<Self, QError> {
        Self::parse(format, text, &ConfigLimits::default())
    }

    /// Reads the assembled record document within the provider's limits.
    pub(crate) fn from_records(
        definition: &crate::directorates::m::config::StoredRecord,
        limits: &ConfigLimits,
    ) -> Result<Self, QError> {
        if !limits.loadout_bytes.allows(definition.text().len()) {
            return Err(too_large(None, limits));
        }
        let document = definition
            .read::<Document>()
            .map_err(|_| invalid_shape(None))?;
        build_catalog(document, None, limits)
    }

    /// Returns the catalog entry `id` or a schema error when none is declared.
    pub fn entry(&self, id: &str) -> Result<&Loadout, QError> {
        self.loadouts.get(id).ok_or_else(|| {
            QError::new(QErrorKind::Schema, None).because(format!("no [loadout.{id}] is declared"))
        })
    }

    /// The entries a Mission's assignment lists, in the order listed, a repeated one once. An
    /// Agent has no loadout of its own and no entry applies because of its name: no list is no
    /// entry.
    ///
    /// # Errors
    ///
    /// A name that is not declared: it is never swapped for another.
    pub fn resolve(&self, assigned: &[String]) -> Result<Vec<&Loadout>, QError> {
        let mut entries: Vec<&Loadout> = Vec::new();
        for id in assigned {
            let entry = self.entry(id)?;
            if !entries.iter().any(|seen| seen.id == entry.id) {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    /// The loadout a Run is handed when its Mission is assigned `assigned`: the entries combined
    /// in the order listed, `None` for no list. Their MCP servers, overlays, secret references and
    /// accepted parts are joined, each once, in that order, and their environments are laid
    /// together.
    ///
    /// # Errors
    ///
    /// A name that is not declared, or two entries that set different sandbox profiles or give
    /// one variable (in the same Operation, when it is an Operation's) different values; the
    /// reason names both entries and the item. Nothing is merged silently.
    pub fn combine(&self, assigned: &[String]) -> Result<Option<Loadout>, QError> {
        let entries = self.resolve(assigned)?;
        let Some((first, rest)) = entries.split_first() else {
            return Ok(None);
        };
        let mut combined = (*first).clone();
        let mut sandbox_by = first.sandbox.as_ref().map(|_| first.id.as_str());
        let mut env_by: BTreeMap<&str, &str> = first
            .env
            .values()
            .keys()
            .map(|name| (name.as_str(), first.id.as_str()))
            .collect();
        let mut operation_env_by: BTreeMap<(&str, &str), &str> = first
            .operation_env
            .iter()
            .flat_map(|(operation, env)| {
                env.values()
                    .keys()
                    .map(move |name| ((operation.as_str(), name.as_str()), first.id.as_str()))
            })
            .collect();
        let refused = |by: &str, entry: &Loadout, item: String| {
            QError::new(QErrorKind::Schema, None).because(format!(
                "loadouts {by:?} and {:?} conflict: {item}",
                entry.id
            ))
        };
        for entry in rest {
            if let Some(sandbox) = &entry.sandbox {
                match (&combined.sandbox, sandbox_by) {
                    (Some(held), Some(by)) if held != sandbox => {
                        return Err(refused(
                            by,
                            entry,
                            format!("the sandbox is {held:?} in one and {sandbox:?} in the other"),
                        ));
                    }
                    (Some(_), _) => {}
                    (None, _) => {
                        combined.sandbox = Some(sandbox.clone());
                        sandbox_by = Some(entry.id.as_str());
                    }
                }
            }
            for (name, value) in entry.env.values() {
                if let Some(held) = combined.env.0.get(name)
                    && held != value
                {
                    return Err(refused(
                        env_by.get(name.as_str()).copied().unwrap_or_default(),
                        entry,
                        format!("env {name} has different values"),
                    ));
                }
                env_by.entry(name).or_insert(entry.id.as_str());
                combined.env.0.insert(name.clone(), value.clone());
            }
            for (operation, env) in &entry.operation_env {
                let held_env = combined.operation_env.entry(operation.clone()).or_default();
                for (name, value) in env.values() {
                    if let Some(held) = held_env.0.get(name)
                        && held != value
                    {
                        return Err(refused(
                            operation_env_by
                                .get(&(operation.as_str(), name.as_str()))
                                .copied()
                                .unwrap_or_default(),
                            entry,
                            format!("env {name} in Operation {operation:?} has different values"),
                        ));
                    }
                    operation_env_by
                        .entry((operation.as_str(), name.as_str()))
                        .or_insert(entry.id.as_str());
                    held_env.0.insert(name.clone(), value.clone());
                }
            }
            for (held, more) in [
                (&mut combined.mcp, &entry.mcp),
                (&mut combined.overlays, &entry.overlays),
                (&mut combined.secrets, &entry.secrets),
                (&mut combined.accept, &entry.accept),
            ] {
                for name in more {
                    if !held.contains(name) {
                        held.push(name.clone());
                    }
                }
            }
            combined.reviewed.extend(entry.reviewed.iter().cloned());
            combined.parts.push(entry.id.clone());
        }
        combined.id = combined.parts.join("+");
        Ok(Some(combined))
    }

    /// Whether a lease for `loadout` may hold the secret `name` it declares ([`SecretDefinition::given_to`]).
    pub(crate) fn may_give(&self, loadout: &Loadout, name: &str) -> bool {
        use crate::directorates::m::config::ConfigRecord;
        use secret_use::SecretUser;
        let definition = self.secret(name);
        match &loadout.names {
            Named::Entries => loadout.parts.iter().any(|part| {
                self.loadouts
                    .get(part)
                    .is_some_and(|entry| entry.secrets.iter().any(|held| held == name))
                    && definition.given_to(SecretUser::Record(ConfigRecord::Loadout, part))
            }),
            Named::Account {
                pool,
                account,
                settings,
            } => {
                let user = |key| SecretUser::Account { pool, account, key };
                let mut keys = settings
                    .iter()
                    .filter(|(_, secret)| *secret == name)
                    .map(|(key, _)| Some(key.as_str()))
                    .peekable();
                if keys.peek().is_none() {
                    definition.given_to(user(None))
                } else {
                    keys.any(|key| definition.given_to(user(key)))
                }
            }
            Named::Route(agent) => {
                definition.given_to(SecretUser::Record(ConfigRecord::Agent, agent))
            }
        }
    }

    /// Returns the named sandbox profile, or `None` when the loadout has none.
    pub fn sandbox_for(&self, loadout: &Loadout) -> Option<&SandboxProfile> {
        loadout
            .sandbox
            .as_deref()
            .and_then(|name| self.sandboxes.get(name))
    }

    /// Returns a loadout's declared MCP servers in loadout order.
    pub fn servers_for(&self, loadout: &Loadout) -> Result<Vec<&McpServer>, QError> {
        if self.combine(&loadout.parts).ok().flatten().as_ref() != Some(loadout) {
            return Err(QError::new(QErrorKind::Schema, None).because(format!(
                "loadout {:?} is not the one this catalog declares",
                loadout.id
            )));
        }
        loadout
            .mcp
            .iter()
            .map(|name| {
                self.servers.get(name).ok_or_else(|| {
                    QError::new(QErrorKind::Schema, None).because(format!(
                        "loadout {:?}: mcp server {name:?} is not defined",
                        loadout.id
                    ))
                })
            })
            .collect()
    }

    /// Iterates over Agent loadouts in stable codename order.
    pub fn loadouts(&self) -> impl Iterator<Item = &Loadout> {
        self.loadouts.values()
    }

    /// Iterates over sandbox profiles in stable name order.
    pub fn sandboxes(&self) -> impl Iterator<Item = &SandboxProfile> {
        self.sandboxes.values()
    }

    /// Iterates over MCP server declarations in stable name order.
    pub fn mcp_servers(&self) -> impl Iterator<Item = &McpServer> {
        self.servers.values()
    }

    /// The `[overlay.<name>]` records by identity (the name normalized).
    pub fn overlays(&self) -> &BTreeMap<String, overlays::OverlayRecord> {
        &self.overlays
    }

    /// Whether `loadout` names a secret, itself or for an overlay it issues.
    pub fn names_secrets(&self, loadout: &Loadout) -> bool {
        !loadout.secrets.is_empty()
            || loadout
                .overlays
                .iter()
                .filter_map(|name| self.overlay(name))
                .any(|overlay| !overlay.secrets().is_empty())
    }

    /// The overlay `name` names, compared as an identity.
    pub fn overlay(&self, name: &str) -> Option<&overlays::OverlayRecord> {
        self.overlays.get(&coqui_aos::normalize_name(name))
    }

    /// How the secret `name` reaches a Run: its `[secret.<name>]` table, or every default.
    pub fn secret(&self, name: &str) -> SecretDefinition {
        self.secrets.get(name).cloned().unwrap_or_else(|| {
            #[allow(unused_mut)]
            let mut definition = SecretDefinition::new(name);
            #[cfg(test)]
            if let Some(provider) = &self.default_provider {
                definition.source.provider = provider.clone();
            }
            definition
        })
    }

    /// Whether `name` is defined by a `[secret.<name>]` table.
    pub fn knows_secret(&self, name: &str) -> bool {
        self.secrets.contains_key(name)
    }

    /// The definition of every secret any loadout or pool account names, in stable name
    /// order.
    pub fn secrets(&self) -> Vec<SecretDefinition> {
        let names: std::collections::BTreeSet<&str> = self
            .loadouts
            .values()
            .flat_map(|loadout| loadout.secrets.iter().map(String::as_str))
            .chain(self.secrets.keys().map(String::as_str))
            .chain(
                self.pools
                    .values()
                    .flat_map(AccountPool::accounts)
                    .flat_map(Account::secret_names),
            )
            .collect();
        names.into_iter().map(|name| self.secret(name)).collect()
    }
}
/// Builds a [`LoadoutCatalog`]: set what differs from the defaults, then [`build`](Self::build).
#[derive(Debug, Clone)]
#[must_use]
pub struct LoadoutCatalogBuilder(LoadoutCatalog);

impl LoadoutCatalog {
    /// A builder over the default [`LoadoutCatalog`].
    pub fn builder() -> LoadoutCatalogBuilder {
        LoadoutCatalogBuilder(Self::default())
    }

    /// A builder over this value, to change what it holds.
    pub fn into_builder(self) -> LoadoutCatalogBuilder {
        LoadoutCatalogBuilder(self)
    }
}

impl LoadoutCatalogBuilder {
    /// The finished [`LoadoutCatalog`].
    #[must_use]
    pub fn build(self) -> LoadoutCatalog {
        self.0
    }

    /// Every secret that reads with the `file` provider by default reads with `provider`
    /// instead, and so does a name no table defines: for tests, which hand every secret to one
    /// fake provider.
    #[cfg(test)]
    pub(crate) fn default_secret_provider(mut self, provider: &str) -> Self {
        let names: Vec<String> = self.0.secrets().iter().map(|d| d.name.clone()).collect();
        for name in names {
            let mut definition = self.0.secret(&name);
            if definition.source.provider == "file" {
                definition.source.provider = provider.to_owned();
            }
            self.0.secrets.insert(name, definition);
        }
        self.0.default_provider = Some(provider.to_owned());
        self
    }
}

impl LoadoutCatalogBuilder {
    /// Adds an account pool, replacing one with the same ID; the way in for pools built in
    /// code. Its accounts' secrets are defined as an unnamed `[secret.<name>]` is.
    ///
    /// # Errors
    ///
    /// A [`QErrorKind::Schema`] error whose [`QError::reason`] names what is wrong.
    pub fn pool(mut self, pool: AccountPool) -> Result<Self, QError> {
        pool.validate()
            .and_then(|()| refuse_green_ink(&pool, &self.0.secrets))
            .map_err(|reason| QError::new(QErrorKind::Schema, None).because(reason))?;
        self.0.pools.insert(pool.id().to_owned(), pool);
        for loadout in self.0.loadouts.values() {
            for env in std::iter::once(&loadout.env).chain(loadout.operation_env.values()) {
                self.0
                    .check_run_env(env, Limit::UNBOUNDED)
                    .map_err(|reason| {
                        QError::new(QErrorKind::Schema, None)
                            .because(format!("loadout {:?}: {reason}", loadout.id))
                    })?;
            }
        }
        Ok(self)
    }
}

impl FromValue for LoadoutCatalog {
    const KINDS: guatiao::Kinds = guatiao::Kinds::MAP;

    fn from_value(value: &Value) -> Result<Self, MapError> {
        let limits = ConfigLimits::default();
        let bytes = serde_json::to_vec(&guatiao_serde::Serializable::from(value))
            .map_err(|_| MapError::bad_value("a loadout document"))?;
        if !limits.loadout_bytes.allows(bytes.len()) {
            return Err(MapError::bad_value(too_large(None, &limits).to_string()));
        }
        build_catalog(Document::from_value(value)?, None, &limits)
            .map_err(|error| MapError::bad_value(error.to_string()))
    }
}

impl Schema for LoadoutCatalog {
    fn kind(alloc: Alloc) -> guatiao::schema::KindBuilder {
        Document::kind(alloc)
    }
}

#[derive(Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
struct Document {
    #[serde(default)]
    #[map(default)]
    loadout: BTreeMap<String, RawLoadout>,
    #[serde(default)]
    #[map(default)]
    sandbox: BTreeMap<String, RawSandbox>,
    #[serde(default)]
    #[map(default)]
    mcp: BTreeMap<String, RawMcpServer>,
    #[serde(default)]
    #[map(default)]
    overlay: BTreeMap<String, RawOverlay>,
    #[serde(default)]
    #[map(default)]
    secret: BTreeMap<String, RawSecret>,
    #[serde(default)]
    #[map(default)]
    secret_provider: BTreeMap<String, RawSecretProvider>,
    #[serde(default)]
    #[map(default)]
    pool: BTreeMap<String, RawPool>,
}

/// The vocabulary word `text` spells, or `None`.
fn word<T: FromValue>(text: &str) -> Option<T> {
    T::from_value(&guatiao::Value::from(text)).ok()
}

#[derive(Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
struct RawPool {
    handler: String,
    #[serde(default)]
    #[map(default)]
    operations: Vec<String>,
    strategy: Option<OneOrInOrder<String>>,
    login_command: Option<Vec<String>>,
    #[serde(default)]
    #[map(default)]
    named_only: bool,
    #[serde(default)]
    #[map(default)]
    allow_inline_credentials: bool,
    /// The scope whose key seals a credential written in the record; `global` when unset.
    credential_scope: Option<String>,
    assistant_network: Option<crate::NetworkPolicy>,
    #[serde(default)]
    #[map(default)]
    assistant_allowed_hosts: Vec<String>,
    #[serde(default)]
    #[map(default)]
    account: BTreeMap<String, RawAccount>,
}

#[derive(Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
struct RawAccount {
    provider: Option<String>,
    kind: String,
    #[serde(default)]
    #[map(default)]
    settings: crate::provider_settings::ChosenSettings,
    /// `secret` (the default) or `sign-in`: where a provided kind's credentials come from.
    credentials: Option<String>,
    secret: Option<String>,
    dir: Option<String>,
    env: Option<String>,
    #[serde(default)]
    #[map(default)]
    priority: i64,
    max_concurrent: Option<usize>,
    #[serde(default)]
    #[map(default)]
    labels: BTreeMap<String, String>,
    #[serde(default)]
    #[map(default)]
    files: Vec<String>,
    #[serde(default)]
    #[map(default)]
    renew_command: Vec<String>,
    #[serde(default)]
    #[map(default)]
    renew_env: BTreeMap<String, String>,
    #[serde(default)]
    #[map(default)]
    logout_command: Vec<String>,
}

/// The keys of a stored `pool` record that a policy judges.
pub(crate) fn pool_policy_keys(
    id: &str,
    value: &guatiao::Value,
) -> Result<crate::directorates::m::policies::views::PoolKeys, String> {
    let raw = RawPool::from_value(value).map_err(|error| error.to_string())?;
    let pool = raw.into_pool(id.to_owned())?;
    Ok(crate::directorates::m::policies::views::PoolKeys::of(&pool))
}

/// The facts about the accounts of a stored `pool` record that a policy judges: which of them
/// send their credential over plain `http` to an address that is not this machine's.
pub(crate) fn pool_account_facts(
    id: &str,
    value: &guatiao::Value,
) -> Result<crate::directorates::m::policies::facts::PoolFacts, String> {
    let raw = RawPool::from_value(value).map_err(|error| error.to_string())?;
    let pool = raw.into_pool(id.to_owned())?;
    Ok(crate::directorates::m::policies::facts::PoolFacts::of_pools([&pool]))
}

/// The facts about the secrets of stored `secret` records, read against the stored
/// `secret_provider` records that name where they come from.
pub(crate) fn secret_record_facts(
    secrets: &[(String, crate::directorates::m::config::StoredRecord)],
    providers: &[(String, crate::directorates::m::config::StoredRecord)],
) -> Result<crate::directorates::m::policies::facts::SecretFacts, String> {
    use guatiao::Map;
    let table = |records: &[(String, crate::directorates::m::config::StoredRecord)]| {
        let mut table = Map::new();
        for (key, definition) in records {
            table.set(key, definition.value().clone());
        }
        table
    };
    let mut tables = Map::new();
    if !secrets.is_empty() {
        tables.set("secret", table(secrets));
    }
    if !providers.is_empty() {
        tables.set("secret_provider", table(providers));
    }
    let stored = crate::directorates::m::config::StoredRecord::from_value(&tables.into())?;
    let catalog = LoadoutCatalog::from_records(&stored, &ConfigLimits::default())
        .map_err(|error| error.to_string())?;
    Ok(crate::directorates::m::policies::facts::SecretFacts::of(
        &catalog, None,
    ))
}

/// Refuses a pool record one of whose accounts is of a kind that provides no standard the pool's handler accepts, as
/// the hosts report the kind (`provides`): the message names the account, the standards the handler accepts and the
/// ones the kind provides. A kind whose standards its settings pick, one no host reports and a record that is no
/// readable pool are left to the Station, which asks the provider at claim time.
///
/// # Errors
///
/// Why the pool's handler does not take an account.
pub fn check_pool_acceptance(
    definition: &crate::directorates::m::config::StoredRecord,
    reports: &crate::providers::Reports,
) -> Result<(), String> {
    let Ok(raw) = definition.read::<RawPool>() else {
        return Ok(());
    };
    for (name, account) in &raw.account {
        let Ok(built) = account.account("", name) else {
            continue;
        };
        let Some(provided) = built.provided() else {
            continue;
        };
        let Some(kind) =
            crate::providers::reported_kind(provided.provider_id(), provided.kind_id(), reports)
        else {
            continue;
        };
        // A gateway's standards are its settings' own (`standards`, which the kind's schema marks `x-provides`).
        let provides = if provided.kind_id() == GATEWAY_KIND {
            let named = gateway_standards(provided.chosen_settings());
            if let Some(login) = named
                .iter()
                .find(|standard| !harness_accounts::is_api_standard(standard))
            {
                return Err(format!(
                    "account {name:?}: an {GATEWAY_KIND} account provides API standards (`anthropic-api`, `openai-api`), and no gateway key fills {login:?}, a harness's own login"
                ));
            }
            named
        } else {
            kind.provides.clone()
        };
        if provides.is_empty() {
            continue;
        }
        harness_accounts::accepts(&raw.handler, &provides).map_err(|why| {
            format!(
                "account {name:?}: kind {:?} of provider {:?}: {why}",
                provided.kind_id(),
                provided.provider_id()
            )
        })?;
    }
    Ok(())
}

/// The standards an `api-gateway` account's settings name: its `standards`, a list of ids or text of ids separated by
/// commas or white space.
fn gateway_standards(settings: &crate::provider_settings::ChosenSettings) -> Vec<String> {
    let Some(value) = settings.get("standards") else {
        return Vec::new();
    };
    let listed: Vec<&str> = match <&[Value]>::try_from(value) {
        Ok(items) => items
            .iter()
            .filter_map(|item| <&str>::try_from(item).ok())
            .collect(),
        Err(_) => <&str>::try_from(value).ok().into_iter().collect(),
    };
    let mut found: Vec<String> = Vec::new();
    for id in listed
        .iter()
        .flat_map(|text| text.split(|c: char| c == ',' || c.is_whitespace()))
        .filter(|id| !id.is_empty())
    {
        if !found.iter().any(|known| known == id) {
            found.push(id.to_owned());
        }
    }
    found
}

impl RawAccount {
    /// The account the record names, before its other settings: one of the harness's own kinds, which take no
    /// provider and no settings, or a kind an account provider defines. A kind the table of AI6 does not know
    /// needs `provider`.
    fn account(&self, pool: &str, name: &str) -> Result<Account, String> {
        let at = |reason: String| format!("pool {pool:?} account {name:?}: {reason}");
        if let Some(kind) = AccountKind::parse(&self.kind) {
            if let Some(provider) = &self.provider {
                return Err(at(format!(
                    "kind {:?} is the harness's own and takes no provider (`provider` is {provider:?})",
                    self.kind
                )));
            }
            if !self.settings.is_empty() {
                return Err(at(format!(
                    "kind {:?} is the harness's own and takes no `settings`",
                    self.kind
                )));
            }
            if self.credentials.is_some() {
                return Err(at(format!(
                    "kind {:?} is the harness's own and takes no `credentials` source",
                    self.kind
                )));
            }
            return Ok(Account::new(name, kind));
        }
        let provider = pools::provider_for(self.provider.as_deref(), &self.kind).ok_or_else(|| {
                let renamed = if self.kind == "codex-api-key" {
                    ": an OpenAI API key is \"openai-api-key\""
                } else {
                    ""
                };
                at(if renamed.is_empty() {
                    format!(
                        "kind {:?} is unknown: name the account provider that offers it in `provider`",
                        self.kind
                    )
                } else {
                    format!("kind {:?} is unknown{renamed}", self.kind)
                })
            })?;
        // An old `anthropic-auth-token` is the gateway account it became, with the same address and secret.
        let named = self.provider.as_deref();
        let kind = pools::provider_kind(named, &self.kind);
        let held = pools::provider_settings(named, &self.kind, &self.settings);
        let mut provided = ProvidedAccount::new(provider, kind);
        if let Some(named) = &self.credentials {
            provided = provided
                .credentials_from(word::<CredentialsSource>(named).ok_or_else(|| {
                    at(format!("credentials {named:?} is not secret or sign-in"))
                })?);
        }
        let mut settings = crate::provider_settings::ChosenSettings::new();
        for (key, value) in held.iter() {
            match secret_reference(value) {
                Some(secret) => provided = provided.credential(key, secret),
                None => settings.insert(key, value.clone()),
            }
        }
        Ok(Account::from_provider(name, provided.settings(settings)))
    }
}

/// The secret a setting names when it is `{ secret = "<name>" }`, and nothing else.
fn secret_reference(value: &Value) -> Option<&str> {
    let table = TryAsRef::<Map>::try_as_ref(value)?;
    if table.len() != 1 {
        return None;
    }
    table
        .get("secret")
        .and_then(|name| <&str>::try_from(name).ok())
}

impl RawPool {
    fn into_pool(self, id: String) -> Result<AccountPool, String> {
        let mut pool = AccountPool::new(&id, self.handler)
            .operations(self.operations)
            .named_only(self.named_only)
            .inline_credentials(self.allow_inline_credentials)
            .assistant_network(self.assistant_network, self.assistant_allowed_hosts);
        if let Some(scope) = self.credential_scope.filter(|scope| !scope.is_empty()) {
            if !inline_seal::valid_scope(&scope) {
                return Err(format!(
                    "pool.{id}.credential_scope {:?} is not global, operation:<id> or compartment:<id>",
                    scope.chars().take(64).collect::<String>()
                ));
            }
            pool = pool.seal_credentials_in(scope);
        }
        if let Some(strategy) = self.strategy {
            let strategies = strategy
                .as_slice()
                .iter()
                .map(|name| {
                    word::<PoolStrategy>(name).ok_or_else(|| {
                        format!(
                            "pool {id:?}: strategy {name:?} is not headroom, round_robin or priority"
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            check_strategies(&strategies)
                .map_err(|reason| format!("pool {id:?}: strategy: {reason}"))?;
            pool = pool.strategies(strategies);
        }
        if let Some(command) = self.login_command {
            pool = pool.login_command(command);
        }
        for (name, raw) in self.account {
            let mut account = raw.account(&id, &name)?.priority(raw.priority);
            if let Some(secret) = raw.secret {
                account = account.secret(secret);
            }
            if let Some(dir) = raw.dir {
                account = account.dir(PathBuf::from(dir));
            }
            if let Some(env) = raw.env {
                account = account.env(env);
            }
            if let Some(limit) = raw.max_concurrent {
                account = account.max_concurrent(limit);
            }
            for (key, value) in raw.labels {
                account = account.label(key, value);
            }
            account = account
                .files(raw.files)
                .renew_command(raw.renew_command)
                .logout_command(raw.logout_command);
            for (key, value) in raw.renew_env {
                account = account.renew_env(key, value);
            }
            pool = pool.account(account);
        }
        pool.validate()?;
        Ok(pool)
    }
}

/// `[secret.<name>]`: AI6's keys, then the provider, its key and that provider's fields, flat.
#[derive(Deserialize, Serialize, Schema)]
struct RawSecret {
    env: Option<String>,
    #[serde(default)]
    #[map(default)]
    green_ink: bool,
    #[serde(default)]
    #[map(default)]
    kinds: Vec<String>,
    #[serde(default)]
    #[map(default)]
    targets: Vec<String>,
    #[serde(default)]
    #[map(default)]
    operations: Vec<String>,
    provider: Option<String>,
    key: Option<String>,
    /// Where a secret the gateway made from a credential written in a record came from ([`secret_use::SecretPlace`]).
    moved_from: Option<String>,
    /// The other places a person with the right to a moved credential named it ([`secret_use::SecretPlace`]).
    #[serde(default)]
    #[map(default)]
    named_by: Vec<String>,
    /// The request that put the value, which the sweep reads the answer of.
    put_request: Option<String>,
    /// Replaced or orphaned: kept until its value is removed.
    #[serde(default)]
    #[map(default)]
    retired: bool,
    /// The request that removes the value of a retired secret.
    remove_request: Option<String>,
    /// Removals of the value that failed.
    remove_attempts: Option<u64>,
    /// Unix seconds before which the removal is not asked again.
    remove_after: Option<u64>,
    #[serde(flatten)]
    #[map(skip)]
    fields: SecretFields,
}

impl FromValue for RawSecret {
    const KINDS: guatiao::Kinds = guatiao::Kinds::MAP;

    fn from_value(value: &Value) -> Result<Self, MapError> {
        guatiao_serde::adapt::from_value(value)
    }
}

impl ToValue for RawSecret {
    fn to_value_in(&self, alloc: Alloc) -> Result<Value, ValueError> {
        guatiao_serde::adapt::to_value_in(self, alloc)
    }
}

/// `[secret_provider.<name>]`: the provider and the switch of the record's own, then the provider's settings, flat.
#[derive(Deserialize, Serialize, Schema)]
struct RawSecretProvider {
    provider: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[map(default)]
    ask_this_machine: bool,
    #[serde(flatten)]
    #[map(skip)]
    settings: SecretFields,
}

impl FromValue for RawSecretProvider {
    const KINDS: guatiao::Kinds = guatiao::Kinds::MAP;

    fn from_value(value: &Value) -> Result<Self, MapError> {
        guatiao_serde::adapt::from_value(value)
    }
}

impl ToValue for RawSecretProvider {
    fn to_value_in(&self, alloc: Alloc) -> Result<Value, ValueError> {
        guatiao_serde::adapt::to_value_in(self, alloc)
    }
}

#[derive(Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
struct RawLoadout {
    description: Option<String>,
    #[serde(default)]
    #[map(default)]
    operations: Vec<String>,
    sandbox: Option<String>,
    #[serde(default)]
    #[map(default)]
    mcp: Vec<String>,
    #[serde(default)]
    #[map(default)]
    overlays: Vec<String>,
    #[serde(default)]
    #[map(default)]
    secrets: Vec<String>,
    #[serde(default)]
    #[map(default)]
    accept: Vec<String>,
    #[serde(default)]
    #[map(default)]
    env: RunEnv,
    #[serde(default)]
    #[map(default)]
    operation: BTreeMap<String, RawOperationEnv>,
    /// The variables a person with the right to the secrets has saved ([`moving::REVIEWED_ENV`]).
    #[serde(default)]
    #[map(default)]
    reviewed_env: Vec<String>,
}

/// `[loadout.<id>.operation.<id>]`: what is added in that Operation only.
#[derive(Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
struct RawOperationEnv {
    #[serde(default)]
    #[map(default)]
    env: RunEnv,
}

#[derive(Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
struct RawOverlay {
    source: Option<String>,
    path: Option<String>,
    pin: Option<String>,
    hooks: Option<String>,
    #[serde(default)]
    #[map(default)]
    secrets: Vec<String>,
    #[serde(default)]
    #[map(default)]
    private: bool,
}

impl RawOverlay {
    fn into_record(self, name: &str, chars: Limit) -> Result<overlays::OverlayRecord, String> {
        let key = format!("overlay {name:?}");
        if !coqui_aos::valid_overlay_name(name) {
            return Err(format!(
                "{key}: a name is an ASCII letter, then letters, digits, '_', '.' or '-', ending \
                 in a letter or digit, and no scope label or device name"
            ));
        }
        let from = match (self.source, self.path) {
            (Some(source), None) => overlays::OverlayFrom::Source(
                coqui_aos::Source::parse(&source)
                    .map_err(|error| format!("{key}.source: {error}"))?,
            ),
            (None, Some(path))
                if !path.trim().is_empty()
                    && !path.chars().any(char::is_control)
                    && chars.allows(path.chars().count()) =>
            {
                overlays::OverlayFrom::Path(PathBuf::from(path))
            }
            (None, Some(_)) => {
                return Err(format!(
                    "{key}.path: empty, too long or holding a control character"
                ));
            }
            _ => return Err(format!("{key}: exactly one of source and path")),
        };
        let mut record = overlays::OverlayRecord::new(name, from);
        if let Some(pin) = self.pin {
            record = record
                .into_builder()
                .pinned(
                    coqui_aos::Digest::parse(&pin)
                        .map_err(|reason| format!("{key}.pin: {reason}"))?,
                )
                .build();
        }
        if let Some(hooks) = self.hooks {
            record = record
                .into_builder()
                .hooks_allowed(
                    coqui_aos::Digest::parse(&hooks)
                        .map_err(|reason| format!("{key}.hooks: {reason}"))?,
                )
                .build();
        }
        for secret in &self.secrets {
            validate_name(secret, "secret", QErrorKind::Schema, None)
                .map_err(|_| format!("{key}.secrets: {secret:?} is not a secret name"))?;
        }
        Ok(record
            .into_builder()
            .secrets(self.secrets)
            .private(self.private)
            .build())
    }
}

#[derive(Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
struct RawSandbox {
    #[serde(default = "default_backend")]
    #[map(default = default_backend())]
    backend: String,
    #[serde(default)]
    #[map(default)]
    read_write: Vec<String>,
    #[serde(default)]
    #[map(default)]
    read_only: Vec<String>,
    #[serde(default)]
    #[map(default)]
    network: Vec<String>,
}

#[derive(Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
struct RawMcpServer {
    command: Vec<String>,
    #[serde(default)]
    #[map(default)]
    deny: Vec<String>,
    #[serde(default)]
    #[map(default)]
    optional: bool,
}

fn default_backend() -> String {
    "bubblewrap".to_owned()
}

fn too_large(path: Option<PathBuf>, limits: &ConfigLimits) -> QError {
    QError::new(QErrorKind::TooLarge, path).because(format!(
        "over {} bytes (`[provider] loadout_bytes`)",
        limits.loadout_bytes
    ))
}

fn invalid_shape(path: Option<PathBuf>) -> QError {
    QError::new(QErrorKind::Schema, path)
        .because("a key is unknown, missing or of the wrong type for the loadout schema")
}

fn parse_document(
    format: Format,
    text: &str,
    path: Option<PathBuf>,
    limits: &ConfigLimits,
) -> Result<LoadoutCatalog, QError> {
    if !limits.loadout_bytes.allows(text.len()) {
        return Err(too_large(path, limits));
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let document = match format {
        // TOML reports where it failed, which the others do not.
        Format::Toml => {
            let value = toml::from_str::<toml::Value>(text).map_err(|error| {
                let mut failure = QError::new(QErrorKind::Parse, path.clone());
                if let Some(span) = error.span() {
                    failure = failure.at(text, span.start);
                }
                failure
            })?;
            value
                .try_into::<Document>()
                .map_err(|error: toml::de::Error| {
                    // The toml message can quote the offending value, which may be a secret: say
                    // only that the shape is wrong, at the position given.
                    let mut failure = invalid_shape(path.clone());
                    if let Some(span) = error.span() {
                        failure = failure.at(text, span.start);
                    }
                    failure
                })?
        }
        other => {
            let value =
                parse_as(other, text).map_err(|_| QError::new(QErrorKind::Parse, path.clone()))?;
            Document::from_value(&value).map_err(|_| invalid_shape(path.clone()))?
        }
    };
    build_catalog(document, path, limits)
}

fn build_catalog(
    document: Document,
    path: Option<PathBuf>,
    limits: &ConfigLimits,
) -> Result<LoadoutCatalog, QError> {
    if document.loadout.is_empty()
        && document.pool.is_empty()
        && document.secret.is_empty()
        && document.secret_provider.is_empty()
        && document.overlay.is_empty()
    {
        return Err(QError::new(QErrorKind::Schema, path).because(
            "declare at least one [loadout.<id>], [pool.<id>], [secret.<name>], \
             [secret_provider.<name>] or [overlay.<name>]",
        ));
    }
    build_catalog_parts(document, path, limits)
}

/// The records of the loadout families that cannot be built into a catalog, each as (family,
/// key, why), the reason naming a key or a position and never a value.
///
/// Each record is tried beside the ones already accepted, in the order the families depend on
/// each other, so a record that is only refused for naming one that is not there says so. The
/// families are the keys of [`ConfigRecord::name`](crate::directorates::m::config::ConfigRecord::name):
/// `overlay`, `secret_provider`, `secret`, `mcp`, `sandbox`, `pool` and `loadout`.
pub(crate) fn unreadable_records(
    families: &[(
        &str,
        Vec<(String, crate::directorates::m::config::StoredRecord)>,
    )],
    limits: &ConfigLimits,
) -> Vec<(String, String, String)> {
    const ORDER: [&str; 7] = [
        "overlay",
        "secret_provider",
        "secret",
        "mcp",
        "sandbox",
        "pool",
        "loadout",
    ];
    let mut accepted: BTreeMap<&str, Map> = BTreeMap::new();
    let mut refused = Vec::new();
    for family in ORDER {
        let Some((_, records)) = families.iter().find(|(name, _)| *name == family) else {
            continue;
        };
        for (key, definition) in records {
            let mut trial = accepted.clone();
            trial
                .entry(family)
                .or_default()
                .set(key, definition.value().clone());
            match probe_catalog(&trial, limits) {
                Ok(()) => accepted = trial,
                Err(reason) => refused.push((family.to_owned(), key.clone(), reason)),
            }
        }
    }
    refused
}

/// Whether `tables` build a catalog, without the rule that a catalog declares something.
fn probe_catalog(tables: &BTreeMap<&str, Map>, limits: &ConfigLimits) -> Result<(), String> {
    let mut document = Map::new();
    for (family, table) in tables {
        document.set(family, table.clone());
    }
    let stored = crate::directorates::m::config::StoredRecord::from_value(&document.into())
        .map_err(|reason| reason.to_string())?;
    let document = stored
        .read::<Document>()
        .map_err(|reason| reason.to_string())?;
    build_catalog_parts(document, None, limits)
        .map(drop)
        .map_err(|error| error.to_string())
}

fn build_catalog_parts(
    document: Document,
    path: Option<PathBuf>,
    limits: &ConfigLimits,
) -> Result<LoadoutCatalog, QError> {
    let chars = limits.loadout_value_chars;
    let mut overlay_records = BTreeMap::new();
    for (name, raw) in document.overlay {
        let record = raw
            .into_record(&name, chars)
            .map_err(|reason| QError::new(QErrorKind::Schema, path.clone()).because(reason))?;
        if let Some(other) = overlay_records.insert(record.identity(), record) {
            return Err(QError::new(QErrorKind::Schema, path).because(format!(
                "overlay {name:?} and overlay {:?} are one overlay: names compare in lower case, \
                 '_' and '.' as '-'",
                other.name()
            )));
        }
    }
    let mut pools = BTreeMap::new();
    for (id, raw) in document.pool {
        let pool = raw
            .into_pool(id.clone())
            .map_err(|reason| QError::new(QErrorKind::Schema, path.clone()).because(reason))?;
        pools.insert(id, pool);
    }
    let mut loadouts = BTreeMap::new();
    for (name, raw) in document.loadout {
        let loadout_what = format!("loadout {name:?}");
        validate_name(&name, &loadout_what, QErrorKind::Schema, path.clone())?;
        validate_names(
            &raw.mcp,
            &format!("{loadout_what} mcp"),
            QErrorKind::Schema,
            path.clone(),
            chars,
        )?;
        validate_names(
            &raw.secrets,
            &format!("{loadout_what} secrets"),
            QErrorKind::Schema,
            path.clone(),
            chars,
        )?;
        for secret in &raw.secrets {
            validate_name(
                secret,
                &format!("{loadout_what} secrets entry"),
                QErrorKind::Schema,
                path.clone(),
            )?;
        }
        validate_names(
            &raw.operations,
            &format!("{loadout_what} operations"),
            QErrorKind::Schema,
            path.clone(),
            chars,
        )?;
        if let Some(description) = &raw.description {
            validate_text(
                description,
                &format!("{loadout_what} description"),
                QErrorKind::Schema,
                path.clone(),
                chars,
            )?;
        }
        if let Some(sandbox) = &raw.sandbox {
            validate_name(
                sandbox,
                &format!("{loadout_what} sandbox"),
                QErrorKind::Schema,
                path.clone(),
            )?;
        }
        for part in &raw.accept {
            if !crate::directorates::section_00::loadout::ACCEPTABLE.contains(&part.as_str()) {
                return Err(
                    QError::new(QErrorKind::Schema, path.clone()).because(format!(
                        "{loadout_what} accept: {part:?} is not one of {}",
                        crate::directorates::section_00::loadout::ACCEPTABLE.join(", ")
                    )),
                );
            }
        }
        check_overlay_list(&raw.overlays, Some(&overlay_records)).map_err(|reason| {
            QError::new(QErrorKind::Schema, path.clone())
                .because(format!("loadout {name:?}: {reason}"))
        })?;
        let reviewed = moving::reviewed_values(
            &raw.reviewed_env,
            raw.operation
                .values()
                .map(|operation| operation.env.values())
                .chain([raw.env.values()]),
        );
        loadouts.insert(
            name.clone(),
            Loadout {
                reviewed,
                parts: vec![name.clone()],
                names: Named::Entries,
                id: name,
                description: raw.description,
                operations: raw.operations,
                sandbox: raw.sandbox,
                mcp: raw.mcp,
                overlays: raw.overlays,
                secrets: raw.secrets,
                accept: raw.accept,
                env: raw.env,
                operation_env: raw
                    .operation
                    .into_iter()
                    .map(|(operation, raw)| (operation, raw.env))
                    .collect(),
            },
        );
    }

    let mut sandboxes = BTreeMap::new();
    for (name, raw) in document.sandbox {
        let what = format!("sandbox {name:?}");
        validate_name(&name, &what, QErrorKind::Schema, path.clone())?;
        validate_text(
            &raw.backend,
            &format!("{what} backend"),
            QErrorKind::Schema,
            path.clone(),
            chars,
        )?;
        for (field, values) in [
            ("read_write", &raw.read_write),
            ("read_only", &raw.read_only),
            ("network", &raw.network),
        ] {
            validate_names(
                values,
                &format!("{what} {field}"),
                QErrorKind::Schema,
                path.clone(),
                chars,
            )?;
        }
        sandboxes.insert(
            name.clone(),
            SandboxProfile {
                name,
                backend: raw.backend,
                read_write: raw.read_write,
                read_only: raw.read_only,
                network: raw.network,
            },
        );
    }

    let mut servers = BTreeMap::new();
    for (name, raw) in document.mcp {
        let what = format!("mcp server {name:?}");
        validate_name(&name, &what, QErrorKind::Schema, path.clone())?;
        if raw.command.is_empty() {
            return Err(QError::new(QErrorKind::Schema, path)
                .because(format!("{what} has an empty `command`")));
        }
        for (field, values) in [("command", &raw.command), ("deny", &raw.deny)] {
            for value in values {
                validate_text(
                    value,
                    &format!("{what} {field} entry"),
                    QErrorKind::Schema,
                    path.clone(),
                    chars,
                )?;
            }
        }
        servers.insert(
            name.clone(),
            McpServer {
                name,
                command: raw.command,
                deny: raw.deny,
                optional: raw.optional,
            },
        );
    }

    let mut instances = BTreeMap::new();
    for (name, raw) in document.secret_provider {
        let refused = |reason: String| {
            QError::new(QErrorKind::Schema, path.clone())
                .because(format!("secret_provider {name:?}: {reason}"))
        };
        validate_name(
            &name,
            &format!("secret_provider {name:?}"),
            QErrorKind::Schema,
            path.clone(),
        )?;
        if secret_kind::BUILT_IN.contains(&name.as_str()) || name == secret_kind::REGISTRY_PROVIDER
        {
            return Err(refused(
                "an instance may not take a built-in provider's name".to_owned(),
            ));
        }
        let settings = raw.settings;
        if let Some(reason) = secret_kind::builtin_settings_check(&raw.provider, &settings) {
            return Err(refused(reason));
        }
        instances.insert(
            name.clone(),
            SecretInstance {
                name,
                provider: raw.provider,
                asks_this_machine: raw.ask_this_machine,
                settings,
            },
        );
    }
    for instance in instances.values() {
        if instances.contains_key(&instance.provider) || instance.provider.trim().is_empty() {
            return Err(QError::new(QErrorKind::Schema, path).because(format!(
                "secret_provider {:?}: `provider` names a loaded provider, not another instance",
                instance.name
            )));
        }
    }

    let mut secrets = BTreeMap::new();
    for (name, raw) in document.secret {
        validate_name(
            &name,
            &format!("secret {name:?}"),
            QErrorKind::Schema,
            path.clone(),
        )?;
        let mut definition = SecretDefinition::new(&name);
        if let Some(env) = raw.env {
            definition.env = env;
        }
        let refused = |reason: String| {
            QError::new(QErrorKind::Schema, path.clone())
                .because(format!("secret {name:?}: {reason}"))
        };
        if !agentic_host_child::posix::is_name(&definition.env) {
            return Err(refused(
                "`env` is no environment variable's name".to_owned(),
            ));
        }
        if let Some(provider) = raw.provider {
            if provider.trim().is_empty() {
                return Err(refused("`provider` is empty".to_owned()));
            }
            definition.source.provider = provider;
        }
        if let Some(key) = raw.key {
            definition.source.key = key;
        }
        if let Some(reserved) = raw
            .fields
            .names()
            .find(|field| secret_kind::RESERVED_FIELDS.contains(field))
        {
            return Err(refused(format!(
                "`{reserved}` is not a field of its provider"
            )));
        }
        definition.source.fields = raw.fields;
        let provider = instances
            .get(&definition.source.provider)
            .map_or(definition.source.provider.as_str(), |instance| {
                instance.provider.as_str()
            });
        if let Some(reason) = secret_kind::builtin_fields_check(provider, &definition.source.fields)
        {
            return Err(refused(reason));
        }
        let key = &definition.source.key;
        match provider {
            "env" if !agentic_host_child::posix::is_name(key) => {
                return Err(refused(
                    "`key` of an env secret is an environment variable's name".to_owned(),
                ));
            }
            "file" if key.trim().is_empty() => {
                return Err(refused("`key` of a file secret is its path".to_owned()));
            }
            _ => {}
        }
        validate_names(
            &raw.kinds,
            &format!("secret {name:?} kinds"),
            QErrorKind::Schema,
            path.clone(),
            chars,
        )?;
        if (!raw.kinds.is_empty() || !raw.targets.is_empty()) && !raw.green_ink {
            return Err(refused(
                "`kinds` and `targets` apply only to a green ink secret: set `green_ink = true`"
                    .to_owned(),
            ));
        }
        if raw
            .targets
            .iter()
            .any(|pattern| pattern.trim().is_empty() || globset::Glob::new(pattern).is_err())
        {
            return Err(refused(
                "`targets` holds an empty pattern or one that is no glob".to_owned(),
            ));
        }
        definition.green_ink = raw.green_ink;
        definition.kinds = raw.kinds;
        definition.targets = raw.targets;
        validate_names(
            &raw.operations,
            &format!("secret {name:?} operations"),
            QErrorKind::Schema,
            path.clone(),
            chars,
        )?;
        definition.operations = raw.operations;
        definition.moved = raw.moved_from.map(|mark| secret_use::MovedValue {
            from: secret_use::SecretPlace::parse(&mark),
            named_by: raw
                .named_by
                .iter()
                .filter_map(|place| secret_use::SecretPlace::parse(place))
                .collect(),
        });
        secrets.insert(name, definition);
    }

    for loadout in loadouts.values() {
        if let Some(name) = loadout
            .sandbox
            .as_ref()
            .filter(|name| !sandboxes.contains_key(*name))
        {
            return Err(QError::new(QErrorKind::Schema, path).because(format!(
                "loadout {:?}: sandbox {name:?} is not defined by a [sandbox.<name>]",
                loadout.id
            )));
        }
        if let Some(name) = loadout.mcp.iter().find(|name| !servers.contains_key(*name)) {
            return Err(QError::new(QErrorKind::Schema, path).because(format!(
                "loadout {:?}: mcp server {name:?} is not defined by an [mcp.<name>]",
                loadout.id
            )));
        }
    }

    for pool in pools.values() {
        refuse_green_ink(pool, &secrets)
            .map_err(|reason| QError::new(QErrorKind::Schema, path.clone()).because(reason))?;
    }

    let catalog = LoadoutCatalog {
        loadouts,
        sandboxes,
        servers,
        overlays: overlay_records,
        secrets,
        instances,
        pools,
        #[cfg(test)]
        default_provider: None,
    };
    for loadout in catalog.loadouts.values() {
        catalog
            .check_run_env(&loadout.env, chars)
            .map_err(|reason| {
                QError::new(QErrorKind::Schema, path.clone())
                    .because(format!("loadout {:?}: {reason}", loadout.id))
            })?;
    }
    Ok(catalog)
}

/// Why a list of overlays cannot be issued: a name that is no overlay identity, one named
/// twice (as identities compare), or, with `records`, one no `[overlay.<name>]` defines.
pub(crate) fn check_overlay_list(
    names: &[String],
    records: Option<&BTreeMap<String, overlays::OverlayRecord>>,
) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for name in names {
        if !coqui_aos::valid_overlay_name(name) {
            return Err(format!("overlays: {name:?} is no overlay name"));
        }
        let identity = coqui_aos::normalize_name(name);
        if !seen.insert(identity.clone()) {
            return Err(format!("overlays: {name:?} is named twice"));
        }
        if records.is_some_and(|records| !records.contains_key(&identity)) {
            return Err(format!(
                "overlays: {name:?} is not defined by an [overlay.<name>]"
            ));
        }
    }
    Ok(())
}

/// Refuses a pool account whose secret is a green ink one: a pool account is handed to every
/// Run that draws it, while a green ink credential is only for a step a person approved.
fn refuse_green_ink(
    pool: &AccountPool,
    secrets: &BTreeMap<String, SecretDefinition>,
) -> Result<(), String> {
    for account in pool.accounts() {
        if let Some(name) = account
            .secret_names()
            .into_iter()
            .find(|name| secrets.get(*name).is_some_and(SecretDefinition::green_ink))
        {
            return Err(format!(
                "pool {:?} account {:?}: secret {name:?} is a green ink secret, which is only for \
                 approved steps; give the account a secret of its own",
                pool.id(),
                account.name()
            ));
        }
    }
    Ok(())
}

fn validate_names(
    values: &[String],
    what: &str,
    kind: QErrorKind,
    path: Option<PathBuf>,
    chars: Limit,
) -> Result<(), QError> {
    let mut unique = std::collections::BTreeSet::new();
    for value in values {
        validate_text(value, what, kind, path.clone(), chars)?;
        if !unique.insert(value) {
            return Err(
                QError::new(kind, path).because(format!("{what} lists {value:?} more than once"))
            );
        }
    }
    Ok(())
}

/// Refuses a name that is not 1 to 64 of letters, digits, `_`, `.` and `-` starting with a letter or
/// digit; `what` says whose name it is, so the reason names the table or list at fault.
fn validate_name(
    value: &str,
    what: &str,
    kind: QErrorKind,
    path: Option<PathBuf>,
) -> Result<(), QError> {
    let mut bytes = value.bytes();
    let valid = value.len() <= 64
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'));
    if valid {
        Ok(())
    } else {
        Err(QError::new(kind, path).because(format!(
            "{what} is no name: it is 1 to 64 letters, digits, '_', '.' or '-' and starts with a \
             letter or digit"
        )))
    }
}

/// Refuses an empty value, one over `chars` or one with a control character; the reason names
/// `what` and never echoes the value, which may be a command line.
fn validate_text(
    value: &str,
    what: &str,
    kind: QErrorKind,
    path: Option<PathBuf>,
    chars: Limit,
) -> Result<(), QError> {
    let reason = if value.is_empty() {
        "is empty"
    } else if !chars.allows(value.chars().count()) {
        "is over the loadout value length setting"
    } else if value.chars().any(char::is_control) {
        "has a control character"
    } else {
        return Ok(());
    };
    Err(QError::new(kind, path).because(format!("{what} {reason}")))
}

#[cfg(test)]
mod tests {
    use super::{Account, AccountKind, AccountPool, BTreeMap, PathBuf, RunEnv};
    use super::{ConfigLimits, Format, Limit, LoadoutCatalog, QErrorKind};

    const GOOD: &str = r#"
[loadout.007]
sandbox = "worktree-rw"
mcp = ["filesystem", "shell"]
secrets = ["github-pr"]

[sandbox.worktree-rw]
read_write = ["$WORKTREE"]
read_only = ["/usr", "/etc/ssl"]
network = ["api.github.com:443"]

[mcp.filesystem]
command = ["mcp-server-filesystem", "$WORKTREE"]

[mcp.shell]
command = ["mcp-server-shell", "--flag", "same", "--flag", "same"]
deny = ["git push --force"]
"#;

    #[test]
    fn a_loadout_s_env_is_config_a_run_is_given() {
        let catalog = LoadoutCatalog::from_text(
            Format::Toml,
            "[loadout.007]\nenv = { PATH = \"/opt/tools/bin\", TOOL_MODE = \"\" }\n",
        )
        .unwrap();
        let env = catalog.entry("007").unwrap().env();
        assert_eq!(env.values()["PATH"], "/opt/tools/bin");
        assert_eq!(env.values()["TOOL_MODE"], "", "an empty value is a value");
    }

    const CATALOG: &str = r#"
[loadout.007]
mcp = ["files"]

[loadout.read-only]
sandbox = "ro"
mcp = ["files"]

[loadout.writable]
sandbox = "rw"
mcp = ["files"]

[loadout.review-tools]
mcp = ["files", "diff"]
secrets = ["forge"]

[loadout.docs]
mcp = ["docs"]
secrets = ["wiki", "forge"]
env = { TOOL_MODE = "docs", SHARED = "same" }
accept = ["sandbox_write_unenforced"]

[loadout.env-b]
env = { TOOL_MODE = "other", SHARED = "same" }

[loadout.env-same]
env = { SHARED = "same" }

[loadout.operation-a]
operation.G.env = { ROUTE = "north" }

[loadout.operation-b]
operation.G.env = { ROUTE = "south" }

[sandbox.ro]
read_only = ["$WORKTREE"]

[sandbox.rw]
read_write = ["$WORKTREE"]

[mcp.files]
command = ["mcp-files"]

[mcp.diff]
command = ["mcp-diff"]

[mcp.docs]
command = ["mcp-docs"]
"#;

    fn named(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn an_agent_has_no_loadout_default() {
        let catalog = LoadoutCatalog::from_text(Format::Toml, CATALOG).unwrap();
        // An entry whose ID is an Agent's codename is an entry like any other: no Agent takes it
        // for being named so, and nothing is chosen for a Mission that is assigned none.
        assert!(catalog.entry("007").is_ok());
        assert!(catalog.resolve(&[]).unwrap().is_empty());
        assert!(catalog.combine(&[]).unwrap().is_none());
        // It is what the assignment lists, in the order listed, a repeat once.
        let ids = |list: &[&str]| {
            catalog.resolve(&named(list)).map(|found| {
                found
                    .iter()
                    .map(|each| each.id().to_owned())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(ids(&["read-only", "007"]).unwrap(), ["read-only", "007"]);
        assert_eq!(ids(&["007", "docs", "007"]).unwrap(), ["007", "docs"]);
        // A name that is not declared is never swapped for another entry.
        let error = ids(&["007", "missing"]).unwrap_err().to_string();
        assert!(error.contains("[loadout.missing]"), "{error}");
        // The entry is the same whichever Agent runs it, and has no Agent of its own.
        let entry = catalog.entry("review-tools").unwrap();
        assert_eq!(entry.id(), "review-tools");
        assert_eq!(entry.mcp_names(), ["files", "diff"]);
    }

    #[test]
    fn two_loadouts_combine_in_order() {
        let catalog = LoadoutCatalog::from_text(Format::Toml, CATALOG).unwrap();
        let combined = |list: &[&str]| catalog.combine(&named(list)).unwrap().unwrap();
        let one = combined(&["review-tools"]);
        assert_eq!(one, *catalog.entry("review-tools").unwrap());

        let first = combined(&["docs", "review-tools"]);
        assert_eq!(first.id(), "docs+review-tools");
        assert_eq!(first.parts(), ["docs", "review-tools"]);
        assert_eq!(first.mcp_names(), ["docs", "files", "diff"]);
        assert_eq!(first.secret_names(), ["wiki", "forge"], "each once");
        assert_eq!(first.accepted(), ["sandbox_write_unenforced"]);
        assert_eq!(first.env().values()["TOOL_MODE"], "docs");
        // The other order lists the other loadout's parts first.
        let second = combined(&["review-tools", "docs"]);
        assert_eq!(second.mcp_names(), ["files", "diff", "docs"]);
        assert_eq!(second.secret_names(), ["forge", "wiki"]);
        // What the harness is handed follows the same order, with the sandbox of whichever sets one.
        let run = catalog
            .run_loadout(&combined(&["review-tools", "read-only", "docs"]))
            .unwrap();
        let servers: Vec<&str> = run
            .mcp_servers
            .iter()
            .map(|server| server.name.as_str())
            .collect();
        assert_eq!(servers, ["files", "diff", "docs"]);
        assert_eq!(
            run.sandbox.as_ref().map(|each| each.name.as_str()),
            Some("ro")
        );
        // Two that agree on a sandbox or a value are not in conflict.
        assert!(catalog.combine(&named(&["read-only", "read-only"])).is_ok());
        let agreed = combined(&["docs", "env-same"]);
        assert_eq!(agreed.env().values()["SHARED"], "same");
        // A combined loadout is not one another catalog may be handed.
        let other =
            LoadoutCatalog::from_text(Format::Toml, "[loadout.docs]\nenv = { A = 'b' }").unwrap();
        assert!(other.servers_for(&first).is_err());
    }

    #[test]
    fn conflicting_loadouts_are_refused_naming_both() {
        let catalog = LoadoutCatalog::from_text(Format::Toml, CATALOG).unwrap();
        let refused = |list: &[&str]| {
            catalog
                .combine(&named(list))
                .expect_err("they conflict")
                .to_string()
        };
        let sandbox = refused(&["read-only", "writable"]);
        assert!(
            sandbox.contains("read-only") && sandbox.contains("writable"),
            "{sandbox}"
        );
        assert!(sandbox.contains("sandbox"), "{sandbox}");
        let env = refused(&["review-tools", "docs", "env-b"]);
        assert!(env.contains("docs") && env.contains("env-b"), "{env}");
        assert!(env.contains("TOOL_MODE"), "names the variable: {env}");
        assert!(
            !env.contains("\"other\""),
            "environment value echoed: {env}"
        );
        let operation = refused(&["operation-a", "operation-b"]);
        assert!(
            operation.contains("operation-a") && operation.contains("operation-b"),
            "{operation}"
        );
        assert!(
            operation.contains("ROUTE") && operation.contains("\"G\""),
            "{operation}"
        );
        assert!(!operation.contains("\"north\"") && !operation.contains("\"south\""));
    }

    #[test]
    fn a_revision_follows_what_a_run_is_handed_from_the_entry() {
        let revision = |text: &str, id: &str| {
            let catalog = LoadoutCatalog::from_text(Format::Toml, text).unwrap();
            catalog.revision(catalog.entry(id).unwrap()).unwrap()
        };
        let base = revision(CATALOG, "read-only");
        assert_eq!(base, revision(CATALOG, "read-only"), "it is a digest");
        assert_eq!(base.len(), 16);
        assert_ne!(base, revision(CATALOG, "review-tools"));
        // A server or profile the entry names changing changes it, though the entry's own record
        // does not.
        let changed = CATALOG.replace("read_only = [\"$WORKTREE\"]", "read_only = [\"/usr\"]");
        assert_ne!(base, revision(&changed, "read-only"));
        let changed = CATALOG.replace("command = [\"mcp-files\"]", "command = [\"mcp-files2\"]");
        assert_ne!(base, revision(&changed, "read-only"));
        // An entry another entry's change does not reach keeps its revision.
        let changed = CATALOG.replace("command = [\"mcp-diff\"]", "command = [\"mcp-diff2\"]");
        assert_eq!(base, revision(&changed, "read-only"));
    }

    #[test]
    fn a_loadout_s_env_may_not_take_a_credential_s_variable() {
        let secret = "[secret.forge]\nenv = \"GH_TOKEN\"\n";
        let pool = "[pool.team]\nhandler = \"claude\"\n[pool.team.account.a]\nkind = \"config-dir\"\ndir = \"/x\"\nenv = \"TEAM_LOGIN\"\n";
        for (document, name) in [
            (
                "env = { ANTHROPIC_API_KEY = \"planted\" }\n".to_owned(),
                "ANTHROPIC_API_KEY",
            ),
            (
                "env = { anthropic_api_key = \"planted\" }\n".to_owned(),
                "anthropic_api_key",
            ),
            (
                "env = { CODEX_HOME = \"planted\" }\n".to_owned(),
                "CODEX_HOME",
            ),
            (
                "secrets = [\"forge\"]\nenv = { GH_TOKEN = \"planted\" }\n".to_owned() + secret,
                "GH_TOKEN",
            ),
            // A secret no loadout names yet is still a secret's variable.
            (
                "env = { GH_TOKEN = \"planted\" }\n".to_owned() + secret,
                "GH_TOKEN",
            ),
            // Named, with its variable left to the default.
            (
                "secrets = [\"forge-token\"]\nenv = { FORGE_TOKEN = \"planted\" }\n".to_owned(),
                "FORGE_TOKEN",
            ),
            (
                "env = { TEAM_LOGIN = \"planted\" }\n".to_owned() + pool,
                "TEAM_LOGIN",
            ),
            (
                "env = { AI6_GREEN_INK_GATE = \"planted\" }\n".to_owned(),
                "AI6_GREEN_INK_GATE",
            ),
            (
                "env = { AI6_ANYTHING = \"planted\" }\n".to_owned(),
                "AI6_ANYTHING",
            ),
            (
                "env = { \"NOT A NAME\" = \"planted\" }\n".to_owned(),
                "NOT A NAME",
            ),
            (
                "env = { BAD_VALUE = \"line\\nbreak planted\" }\n".to_owned(),
                "BAD_VALUE",
            ),
        ] {
            let text = format!("[loadout.007]\n{document}");
            let refused = LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, &text)
                .unwrap_err();
            assert_eq!(refused.kind(), QErrorKind::Schema, "{text}");
            let reason = refused.reason().unwrap_or_default().to_owned();
            assert!(reason.contains(name), "{text}: {reason}");
            assert!(reason.contains("007"), "{text}: {reason}");
            assert!(
                !reason.contains("planted"),
                "a value is not repeated: {reason}"
            );
        }
        let limits = ConfigLimits {
            loadout_value_chars: Limit::at(4),
            ..ConfigLimits::default()
        };
        let long = "[loadout.007]\nenv = { PATH = \"/opt/tools\" }\n";
        assert!(
            LoadoutCatalog::parse(crate::bootstrap::format::Format::Toml, long, &limits).is_err()
        );
    }

    #[test]
    fn a_pool_added_in_code_is_checked_against_a_loadout_s_env() {
        let catalog = LoadoutCatalog::from_text(
            Format::Toml,
            "[loadout.007]\nenv = { TEAM_LOGIN = \"x\" }\n",
        )
        .unwrap();
        let pool = AccountPool::new("team", "claude").account(
            Account::new("a", AccountKind::ConfigDir)
                .dir(PathBuf::from("/x"))
                .env("TEAM_LOGIN".to_owned()),
        );
        let refused = catalog.into_builder().pool(pool).unwrap_err();
        assert!(
            refused.reason().unwrap_or_default().contains("TEAM_LOGIN"),
            "{refused}"
        );
    }

    #[test]
    fn the_env_type_reads_and_writes_as_a_table_for_any_record_that_holds_one() {
        use crate::guatiao::{FromValue, ToValue};
        let env = RunEnv::from(BTreeMap::from([("PATH".to_owned(), "/bin".to_owned())]));
        assert_eq!(RunEnv::from_value(&env.to_value().unwrap()).unwrap(), env);
        let by_serde: RunEnv = toml::from_str::<toml::Table>("PATH = \"/bin\"\n")
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(by_serde, env);
    }

    #[test]
    fn loadout_references_resolve_and_keep_declared_server_order() {
        let catalog =
            LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, GOOD).unwrap();
        let loadout = catalog.entry("007").unwrap();

        assert_eq!(loadout.sandbox_name(), Some("worktree-rw"));
        assert_eq!(loadout.mcp_names(), ["filesystem", "shell"]);
        assert_eq!(loadout.secret_names(), ["github-pr"]);
        assert_eq!(
            catalog.sandbox_for(loadout).unwrap().read_write(),
            ["$WORKTREE"]
        );
        let servers = catalog.servers_for(loadout).unwrap();
        assert_eq!(
            servers
                .iter()
                .map(|server| server.name())
                .collect::<Vec<_>>(),
            ["filesystem", "shell"]
        );
        assert_eq!(
            servers[1].command(),
            ["mcp-server-shell", "--flag", "same", "--flag", "same"]
        );
        assert_eq!(servers[1].deny(), ["git push --force"]);
    }

    #[test]
    fn unknown_fields_and_references_fail_schema_validation() {
        for input in [
            "[loadout.007]\nunknown = 'x'",
            "[loadout.007]\nmcp = ['missing']",
            "[loadout.007]\nsandbox = 'missing'",
            "[loadout.007]\nmcp = ['x', 'x']",
            "[loadout.007]\nsecrets = ['bad name']",
            "[unknown]\nvalue = 1",
        ] {
            let error = LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, input)
                .unwrap_err();
            assert_eq!(error.kind(), QErrorKind::Schema);
        }
    }

    #[test]
    fn every_schema_error_names_a_reason_and_never_echoes_a_value() {
        for (input, reason) in [
            ("[loadout.007]\nunknown = 'x'", "wrong type"),
            ("[loadout.007]\nmcp = ['missing']", "mcp server \"missing\""),
            ("[loadout.007]\nsandbox = 'missing'", "sandbox \"missing\""),
            ("[loadout.007]\nmcp = ['x', 'x']", "more than once"),
            (
                "[loadout.007]\nsecrets = ['bad name']",
                "secrets entry is no name",
            ),
            (
                "[loadout.'bad name']\nmcp = []",
                "loadout \"bad name\" is no name",
            ),
            ("[loadout.007]\nmcp = ['']", "mcp is empty"),
            (
                "[sandbox.s]\nbackend = ''",
                "sandbox \"s\" backend is empty",
            ),
            (
                "[sandbox.s]\nread_only = [\"a\\u0007b\"]",
                "control character",
            ),
            ("[mcp.m]\ncommand = []", "empty `command`"),
            (
                "[mcp.m]\ncommand = ['a']\ndeny = ['']",
                "deny entry is empty",
            ),
            (
                "[secret.s]\nenv = 'not a variable'",
                "`env` is no environment",
            ),
            ("[secret.s]\nkinds = ['git']", "green_ink = true"),
            (
                "[secret.s]\ngreen_ink = true\ntargets = ['[']",
                "`targets` holds an empty pattern",
            ),
            ("[secret.'a b']\nenv = 'X'", "secret \"a b\" is no name"),
        ] {
            // A document declares at least one loadout, pool, secret or overlay.
            let input = if input.starts_with("[loadout") || input.starts_with("[secret") {
                input.to_owned()
            } else {
                format!(
                    "[loadout.zz]
{input}"
                )
            };
            let error = LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, &input)
                .unwrap_err();
            assert_eq!(error.kind(), QErrorKind::Schema, "{input}");
            let said = error
                .reason()
                .unwrap_or_else(|| panic!("no reason: {input}"));
            assert!(said.contains(reason), "{input}: {said}");
        }
        let catalog =
            LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, GOOD).unwrap();
        let error = catalog.entry("nobody").unwrap_err();
        assert!(error.reason().unwrap().contains("nobody"));
        let foreign = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.other]\nenv = { A = 'b' }",
        )
        .unwrap()
        .entry("other")
        .unwrap()
        .clone();
        assert!(
            catalog
                .servers_for(&foreign)
                .unwrap_err()
                .reason()
                .is_some()
        );
        // A toml message can quote a secret literal; the reason says only the shape is wrong.
        let error = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\nmcp = 'TOP-SECRET'",
        )
        .unwrap_err();
        assert!(error.reason().is_some());
        assert!(!error.to_string().contains("TOP-SECRET"));
    }

    #[test]
    fn malformed_toml_reports_position_without_echoing_input() {
        let input = "[loadout.007]\nsecret = \"TOP-SECRET\n";
        let error =
            LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, input).unwrap_err();

        assert_eq!(error.kind(), QErrorKind::Parse);
        assert!(error.line().is_some());
        assert!(error.column().is_some());
        assert!(!error.to_string().contains("TOP-SECRET"));
        assert!(!format!("{error:?}").contains("TOP-SECRET"));
    }

    #[test]
    fn duplicate_table_keys_are_parse_errors_and_bom_is_accepted() {
        let duplicate = "[loadout.007]\nsandbox = 'one'\nsandbox = 'two'";
        assert_eq!(
            LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, duplicate)
                .unwrap_err()
                .kind(),
            QErrorKind::Parse
        );
        assert!(
            LoadoutCatalog::from_text(
                crate::bootstrap::format::Format::Toml,
                &format!("\u{feff}{GOOD}")
            )
            .is_ok()
        );
    }

    #[test]
    fn a_loadout_document_reads_from_toml_json_and_yaml_by_format_or_extension() {
        let toml = "[loadout.007]\nenv = { A = 'b' }\n";
        let json = r#"{"loadout":{"007":{"env":{"A":"b"}}}}"#;
        let yaml = "loadout:\n  '007':\n    env:\n      A: b\n";
        let read = |format, text| LoadoutCatalog::from_text(format, text);
        for (format, text) in [
            (Format::Toml, toml),
            (Format::Json, json),
            (Format::Yaml, yaml),
        ] {
            let catalog = read(format, text).unwrap();
            assert!(catalog.entry("007").is_ok(), "{format}");
        }
        assert_eq!(
            read(Format::Json, toml).unwrap_err().kind(),
            QErrorKind::Parse
        );
        let shape = read(Format::Json, r#"{"loadout":{"007":{"nonsense":1}}}"#);
        assert_eq!(shape.unwrap_err().kind(), QErrorKind::Schema);
        let directory = tempfile::tempdir().unwrap();
        for (name, text) in [("a.json", json), ("a.yaml", yaml), ("a.toml", toml)] {
            let path = directory.path().join(name);
            std::fs::write(&path, text).unwrap();
            let catalog = LoadoutCatalog::load(&path, &ConfigLimits::default()).unwrap();
            assert!(catalog.entry("007").is_ok(), "{name}");
        }
        let odd = directory.path().join("a.txt");
        std::fs::write(&odd, toml).unwrap();
        assert!(LoadoutCatalog::load(&odd, &ConfigLimits::default()).is_err());
    }

    #[test]
    fn loadout_document_size_is_bounded() {
        let input = format!("{GOOD}#{}", " ".repeat(1024 * 1024));
        assert_eq!(
            LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, &input)
                .unwrap_err()
                .kind(),
            QErrorKind::TooLarge
        );
        let roomy = ConfigLimits {
            loadout_bytes: Limit::UNBOUNDED,
            ..ConfigLimits::default()
        };
        assert!(
            LoadoutCatalog::parse(crate::bootstrap::format::Format::Toml, &input, &roomy).is_ok()
        );
        assert!(
            LoadoutCatalog::parse(
                crate::bootstrap::format::Format::Toml,
                GOOD,
                &ConfigLimits::default()
            )
            .is_ok()
        );
        let tight = ConfigLimits {
            loadout_value_chars: Limit::at(3),
            ..ConfigLimits::default()
        };
        assert_eq!(
            LoadoutCatalog::parse(crate::bootstrap::format::Format::Toml, GOOD, &tight)
                .unwrap_err()
                .kind(),
            QErrorKind::Schema
        );
    }

    #[test]
    fn secrets_default_their_variable_and_source_and_green_ink_needs_its_flag() {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            r#"
[loadout.007]
secrets = ["forge-token", "release"]

[secret.release]
env = "GH_TOKEN"
green_ink = true
kinds = ["release", "push"]
provider = "keys"
key = "release"

[secret_provider.keys]
provider = "file"
dir = "/etc/ai6/secrets"
"#,
        )
        .unwrap();
        let forge = catalog.secret("forge-token");
        assert_eq!(forge.env(), "FORGE_TOKEN");
        assert_eq!(
            forge.source(),
            &crate::directorates::q::SecretSource::new("file", "forge-token")
        );
        assert!(!forge.green_ink() && forge.kinds().is_empty());
        let release = catalog.secret("release");
        assert_eq!(
            release.source(),
            &crate::directorates::q::SecretSource::new("keys", "release")
        );
        assert_eq!(catalog.provider_of("keys"), "file");
        assert_eq!(catalog.provider_of("file"), "file");
        assert_eq!(release.env(), "GH_TOKEN");
        assert!(release.green_ink());
        assert_eq!(release.kinds(), ["release", "push"]);
        assert_eq!(
            catalog
                .secrets()
                .iter()
                .map(|definition| definition.name())
                .collect::<Vec<_>>(),
            ["forge-token", "release"]
        );
        for bad in [
            "[loadout.007]\n[secret.x]\nenv = \"not a name\"\n",
            "[loadout.007]\n[secret.x]\nkinds = [\"push\"]\n",
            "[loadout.007]\n[secret.x]\nprovider = \"env\"\nkey = \"\"\n",
            "[loadout.007]\n[secret.x]\nprovider = \"env\"\nkey = \"1x\"\n",
            "[loadout.007]\n[secret.x]\nfrom = { file = \"x\" }\n",
            "[loadout.007]\n[secret.x]\nvalue = \"inline\"\n",
            "[loadout.007]\n[secret.x]\nprovider = \"inline\"\n",
            "[loadout.007]\n[secret.x]\nprovider = \"inline\"\nvalue = \"v\"\nother = 1\n",
            "[loadout.007]\n[secret.x]\nprovider = \"\"\n",
            "[loadout.007]\n[secret.x]\nsecret = \"y\"\n",
            "[secret_provider.file]\nprovider = \"file\"\n",
            "[secret_provider.a]\nprovider = \"b\"\n[secret_provider.b]\nprovider = \"file\"\n",
            "[secret_provider.a]\nprovider = \"file\"\nroot = \"/x\"\n",
            "[secret_provider.a]\nprovider = \"env\"\ndir = \"/x\"\n",
            "[secret_provider.a]\nprovider = \"file\"\n[secret.x]\nprovider = \"a\"\nmount = 1\n",
            "[loadout.007]\n[secret.x]\ntargets = [\"origin:*\"]\n",
            "[loadout.007]\n[secret.x]\ngreen_ink = true\ntargets = [\"refs/[\"]\n",
        ] {
            assert_eq!(
                LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, bad)
                    .unwrap_err()
                    .kind(),
                QErrorKind::Schema,
                "{bad}"
            );
        }
    }

    /// What the hosts report: the gateway provider and its one kind, whose standards its settings name.
    fn gateway_reports() -> Vec<(String, Vec<crate::providers::ProviderEntry>)> {
        let entry: crate::providers::ProviderEntry = serde_json::from_value(serde_json::json!({
            "id": "api_gateway_accounts", "name": "g", "version": "0", "digest": "",
            "kinds": ["account_provider"],
            "account_kinds": [{"id": "api-gateway", "title": "t", "settings": {"properties": {
                "api_key": {"type": "string", "x-sensitive": true},
                "base_url": {"type": "string"},
                "standards": {"type": "array", "x-provides": true}
            }}}]
        }))
        .unwrap();
        vec![("worker".to_owned(), vec![entry])]
    }

    fn accepted(handler: &str, account: &str) -> Result<(), String> {
        let record = crate::directorates::m::config::StoredRecord::from_serde(&serde_json::json!({
            "handler": handler,
            "account": { "gw": serde_json::from_str::<serde_json::Value>(account).unwrap() },
        }))
        .unwrap();
        super::check_pool_acceptance(&record, &gateway_reports())
    }

    /// The standards an `api-gateway` account names are judged against the pool's handler when the record is written,
    /// and a gateway's key fills no harness's own login.
    #[test]
    fn a_gateways_standards_are_checked_against_the_handler_and_name_no_harness_login() {
        let gateway = |standards: &str| {
            format!(
                r#"{{"kind": "api-gateway", "settings": {{"base_url": "https://g.example", "standards": {standards}}}}}"#
            )
        };
        assert_eq!(accepted("claude", &gateway(r#"["anthropic-api"]"#)), Ok(()));
        assert_eq!(
            accepted("claude", &gateway(r#""openai-api, anthropic-api""#)),
            Ok(())
        );
        let wrong = accepted("claude", &gateway(r#"["openai-api"]"#)).unwrap_err();
        assert!(
            wrong.contains("openai-api") && wrong.contains("anthropic-api"),
            "{wrong}"
        );
        let login = accepted("claude", &gateway(r#"["claude-code"]"#)).unwrap_err();
        assert!(
            login.contains("claude-code") && login.contains("harness"),
            "{login}"
        );
        let login = accepted("codex", &gateway(r#"["openai-api", "codex"]"#)).unwrap_err();
        assert!(login.contains("\"codex\""), "{login}");
        // The old kind speaks anthropic-api, which Codex does not take.
        let old = r#"{"kind": "anthropic-auth-token", "settings": {"base_url": "https://g.example", "auth_token": {"secret": "t"}}}"#;
        assert_eq!(accepted("claude", old), Ok(()));
        assert!(accepted("codex", old).is_err());
    }

    #[test]
    fn a_record_that_still_names_the_provider_the_old_kind_had_is_the_same_account() {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[pool.p]
handler = \"claude\"
[pool.p.account.t]
provider = \"api_key_accounts\"
kind = \"anthropic-auth-token\"
[pool.p.account.t.settings]
base_url = \"https://g.example\"
auth_token = { secret = \"t\" }
",
        )
        .unwrap();
        let account = catalog
            .pool("p")
            .unwrap()
            .get("t")
            .unwrap()
            .provided()
            .unwrap();
        assert_eq!(
            (account.provider_id(), account.kind_id()),
            ("api_gateway_accounts", "api-gateway")
        );
        assert_eq!(account.credential_secrets()["api_key"], "t");
    }

    #[test]
    fn a_pool_account_of_a_kind_a_provider_defines_names_the_provider_the_kind_and_its_settings() {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            r#"
[pool.gw]
handler = "claude"

[pool.gw.account.keyed]
kind = "anthropic-api-key"
secret = "team-key"

[pool.gw.account.token]
kind = "anthropic-auth-token"
[pool.gw.account.token.settings]
base_url = "https://gateway.example"
auth_token = { secret = "gateway-token" }

[pool.gw.account.other]
provider = "my_accounts"
kind = "my-kind"
[pool.gw.account.other.settings]
first = { secret = "one" }
second = { secret = "two" }
region = "eu"
"#,
        )
        .unwrap();
        let pool = catalog.pool("gw").unwrap();
        assert!(!pool.allows_inline_credentials(), "strict by default");
        let keyed = pool.get("keyed").unwrap();
        assert_eq!(keyed.kind(), super::AccountKind::Provided);
        let provided = keyed.provided().unwrap();
        assert_eq!(
            (provided.provider_id(), provided.kind_id()),
            ("anthropic_accounts", "anthropic-api-key"),
            "the table of kinds names the provider"
        );
        assert_eq!(keyed.secret_name(), Some("team-key"));
        assert_eq!(keyed.secret_names(), ["team-key"]);
        let token = pool.get("token").unwrap().provided().unwrap();
        assert_eq!(
            (token.provider_id(), token.kind_id()),
            ("api_gateway_accounts", "api-gateway"),
            "the old kind is the gateway account it became"
        );
        assert!(
            token.chosen_settings().contains_key("standards")
                && token.chosen_settings().contains_key("by_standard"),
            "it speaks anthropic-api and gives its key as auth_token"
        );
        assert_eq!(
            token.credential_secrets()["api_key"],
            "gateway-token",
            "the token's secret is the gateway's key"
        );
        assert_eq!(token.base_url(), Some("https://gateway.example"));
        assert!(
            token.chosen_settings().get("api_key").is_none(),
            "a credential is no setting"
        );
        let other = pool.get("other").unwrap();
        assert_eq!(other.provided().unwrap().provider_id(), "my_accounts");
        assert_eq!(
            other
                .provided()
                .unwrap()
                .chosen_settings()
                .get_str("region"),
            Some("eu")
        );
        assert_eq!(other.secret_names(), ["one", "two"]);
        let names: Vec<_> = catalog
            .secrets()
            .iter()
            .map(|definition| definition.name().to_owned())
            .collect();
        assert_eq!(names, ["gateway-token", "one", "team-key", "two"]);
        let loadout = super::Loadout::for_account(pool, other).unwrap();
        assert_eq!(loadout.secret_names(), ["one", "two"]);

        for (bad, expected) in [
            (
                "[pool.p.account.a]\nkind = \"my-kind\"\n",
                "name the account provider that offers it",
            ),
            (
                "[pool.p.account.a]\nkind = \"codex-api-key\"\n",
                "an OpenAI API key is \"openai-api-key\"",
            ),
            (
                "[pool.p.account.a]\nkind = \"config-dir\"\nprovider = \"x\"\ndir = \"/d\"\n",
                "takes no provider",
            ),
            (
                "[pool.p.account.a]\nkind = \"claude-oauth-token\"\n[pool.p.account.a.settings]\nx = 1\n",
                "takes no `settings`",
            ),
            (
                "[pool.p.account.a]\nkind = \"anthropic-api-key\"\ndir = \"/d\"\n",
                "only a config-dir account takes `dir`",
            ),
        ] {
            let error = LoadoutCatalog::from_text(
                crate::bootstrap::format::Format::Toml,
                &format!("[pool.p]\nhandler = \"claude\"\n{bad}"),
            )
            .unwrap_err();
            assert_eq!(error.kind(), QErrorKind::Schema);
            assert!(error.to_string().contains(expected), "{error}");
        }
        let refused = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[pool.p]\nhandler = \"mock-claude\"\n[pool.p.account.a]\nkind = \"anthropic-api-key\"\n",
        )
        .unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("applies no account of a kind an account provider defines"),
            "only claude and codex apply one: {refused}"
        );
        let allowing = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[pool.p]\nhandler = \"claude\"\nallow_inline_credentials = true\n\
             [pool.p.account.a]\nkind = \"anthropic-api-key\"\n[pool.p.account.a.settings]\nbase_url = \"http://gateway.example\"\n",
        )
        .unwrap();
        let allowing_findings =
            crate::directorates::m::policies::EffectivePolicy::shipped_default()
                .judge_pool(allowing.pool("p").unwrap(), None)
                .unwrap();
        assert_eq!(
            allowing_findings.places(),
            [("pool:p", "allow_inline_credentials")]
        );
        let allowing_facts = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_facts(&crate::directorates::m::policies::facts::StationFacts::of(
                &crate::Roster::default(),
                Some(&allowing),
                None,
                None,
                false,
            ))
            .unwrap();
        assert!(
            allowing_facts
                .found
                .iter()
                .any(|f| f.key == "pools.plain_http_beyond_loopback"),
            "{:?}",
            allowing_facts.places()
        );
        let loopback = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[pool.p]\nhandler = \"claude\"\n[pool.p.account.a]\nkind = \"anthropic-api-key\"\n\
             [pool.p.account.a.settings]\nbase_url = \"http://127.0.0.1:9\"\n",
        )
        .unwrap();
        assert!(
            crate::directorates::m::policies::EffectivePolicy::shipped_default()
                .judge_pool(loopback.pool("p").unwrap(), None)
                .unwrap()
                .is_empty()
        );
        let loopback_facts = crate::directorates::m::policies::facts::PoolFacts::of(&loopback);
        assert!(loopback_facts.plain_http_beyond_loopback.is_empty());
    }

    #[test]
    fn the_credential_scope_is_global_unless_the_pool_names_a_valid_one() {
        let pool = |scope: &str| {
            LoadoutCatalog::from_text(
                crate::bootstrap::format::Format::Toml,
                &format!(
                    "[pool.p]\nhandler = \"claude\"\nallow_inline_credentials = true\n{scope}\n\
                     [pool.p.account.a]\nkind = \"anthropic-api-key\"\n"
                ),
            )
        };
        let plain = pool("").unwrap();
        let plain = plain.pool("p").unwrap();
        assert_eq!(plain.credential_scope_text(), "global", "the default");
        let plain_findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_pool(plain, None)
            .unwrap();
        assert_eq!(
            plain_findings.places(),
            [("pool:p", "allow_inline_credentials")]
        );
        let narrowed = pool("credential_scope = \"operation:G\"").unwrap();
        let narrowed = narrowed.pool("p").unwrap();
        assert_eq!(narrowed.credential_scope_text(), "operation:G");
        assert_eq!(
            crate::directorates::m::policies::EffectivePolicy::shipped_default()
                .judge_pool(narrowed, None)
                .unwrap()
                .places(),
            [("pool:p", "allow_inline_credentials")]
        );
        let refused = pool("credential_scope = \"nowhere:x\"")
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("pool.p.credential_scope") && refused.contains("nowhere:x"),
            "{refused}"
        );
    }

    #[test]
    fn a_green_ink_secret_is_unlocked_only_by_its_kinds_and_targets() {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            r#"
[loadout.007]
secrets = ["release", "anything"]

[secret.release]
green_ink = true
kinds = ["release"]
targets = ["tag v1.*"]

[secret.anything]
green_ink = true
"#,
        )
        .unwrap();
        let release = catalog.secret("release");
        assert_eq!(release.targets(), ["tag v1.*"]);
        assert!(release.unlocked_by("release", "tag v1.4.0"));
        assert!(
            !release.unlocked_by("release", "tag v2.0.0"),
            "another target"
        );
        assert!(!release.unlocked_by("push", "tag v1.4.0"), "another kind");
        let facts = crate::directorates::m::policies::facts::SecretFacts::of(&catalog, None);
        assert_eq!(facts.green_ink_unlocked_by_any_target, ["anything"]);
    }

    #[test]
    fn pools_load_with_their_accounts_and_secrets_and_errors_name_the_setting() {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            r#"
[pool.claude-team]
handler = "claude"
operations = ["ai6-*"]
strategy = "round_robin"

[pool.claude-team.account.alice]
kind = "claude-oauth-token"
secret = "alice-token"
priority = 2
max_concurrent = 1
labels = { plan = "max" }

[pool.claude-team.account.bob]
kind = "config-dir"
dir = "/logins/bob"

[pool.codex-team]
handler = "codex"
login_command = ["/opt/codex/bin/codex"]

[pool.codex-team.account.carol]
kind = "openai-api-key"
"#,
        )
        .unwrap();
        let team = catalog.pool("claude-team").unwrap();
        assert_eq!(team.handler(), "claude");
        assert_eq!(team.operation_globs(), ["ai6-*"]);
        assert_eq!(team.balancing(), [super::PoolStrategy::RoundRobin]);
        let alice = team.get("alice").unwrap();
        assert_eq!(alice.kind(), super::AccountKind::ClaudeOauthToken);
        assert_eq!(alice.secret_name(), Some("alice-token"));
        assert_eq!((alice.priority_value(), alice.concurrency()), (2, Some(1)));
        assert_eq!(alice.labels()["plan"], "max");
        assert_eq!(
            team.get("bob").unwrap().login_dir(),
            Some(std::path::Path::new("/logins/bob"))
        );
        assert_eq!(
            catalog.pool("codex-team").unwrap().login(),
            ["/opt/codex/bin/codex"]
        );
        // Account secrets are served like loadout secrets.
        let names: Vec<_> = catalog
            .secrets()
            .iter()
            .map(|definition| definition.name().to_owned())
            .collect();
        assert_eq!(names, ["alice-token", "carol"]);

        let in_order = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[pool.p]\nhandler = \"claude\"\nstrategy = [\"priority\", \"headroom\"]\n[pool.p.account.a]\nkind = \"claude-oauth-token\"\n",
        )
        .unwrap();
        assert_eq!(
            in_order.pool("p").unwrap().balancing(),
            [super::PoolStrategy::Priority, super::PoolStrategy::Headroom]
        );

        for (bad, expected) in [
            ("[pool.p]\nhandler = \"claude\"\n", "has no accounts"),
            (
                "[pool.p]\nhandler = \"claude\"\n[pool.p.account.a]\nkind = \"password\"\n",
                "kind \"password\" is unknown",
            ),
            (
                "[pool.p]\nhandler = \"claude\"\nstrategy = \"random\"\n[pool.p.account.a]\nkind = \"anthropic-api-key\"\n",
                "strategy \"random\"",
            ),
            (
                "[pool.p]\nhandler = \"claude\"\nstrategy = [\"round_robin\", \"priority\"]\n[pool.p.account.a]\nkind = \"anthropic-api-key\"\n",
                "strategy: round_robin",
            ),
            (
                "[pool.p]\nhandler = \"claude\"\nstrategy = [\"priority\", \"random\"]\n[pool.p.account.a]\nkind = \"anthropic-api-key\"\n",
                "strategy \"random\"",
            ),
        ] {
            let error =
                LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, bad).unwrap_err();
            assert_eq!(error.kind(), QErrorKind::Schema);
            assert!(error.to_string().contains(expected), "{error}");
        }
        assert!(
            LoadoutCatalog::from_text(
                crate::bootstrap::format::Format::Toml,
                "[pool.p]\nhandler = \"claude\"\nvalue = 1\n"
            )
            .is_err(),
            "unknown keys are refused"
        );
        let green = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[pool.p]\nhandler = \"claude\"\n[pool.p.account.a]\nkind = \"anthropic-api-key\"\n\
             secret = \"release\"\n[secret.release]\ngreen_ink = true\n",
        )
        .unwrap_err();
        assert!(
            green.to_string().contains("is a green ink secret"),
            "{green}"
        );
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\n[secret.release]\ngreen_ink = true\n",
        )
        .unwrap();
        assert!(
            catalog
                .into_builder()
                .pool(
                    super::AccountPool::new("p", "claude").account(
                        super::Account::from_provider(
                            "a",
                            super::ProvidedAccount::new("anthropic_accounts", "anthropic-api-key")
                        )
                        .secret("release")
                    )
                )
                .unwrap_err()
                .reason()
                .unwrap()
                .contains("green ink"),
            "built in code too"
        );
        assert!(
            LoadoutCatalog::builder()
                .pool(super::AccountPool::new("p", "claude"))
                .unwrap_err()
                .reason()
                .unwrap()
                .contains("has no accounts")
        );
    }

    fn pool_of(account: &str) -> Result<LoadoutCatalog, String> {
        LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            &format!(
                "[pool.p]\nhandler = \"claude\"\n[pool.p.account.a]\nkind = \"litellm\"\n{account}\n\
                 [pool.p.account.a.settings]\nbase_url = \"http://127.0.0.1:1\"\n"
            ),
        )
        .map_err(|error| error.to_string())
    }

    #[cfg(feature = "daemon")]
    #[test]
    fn an_account_names_where_its_credentials_come_from_and_secret_is_the_default() {
        let catalog = pool_of("credentials = \"sign-in\"").unwrap();
        let account = catalog.pool("p").unwrap().get("a").unwrap();
        assert!(account.signs_in());
        assert_eq!(
            account.provided().unwrap().credentials_source(),
            super::CredentialsSource::SignIn
        );
        // What a harness login has, it has: one sealed file, a login the round renews, and no secret to lease.
        assert_eq!(account.login_files(), [super::SIGN_IN_FILE]);
        assert!(account.keeps_login_files());
        assert_eq!(account.secret_name(), None);
        assert!(account.secret_names().is_empty());
        assert!(super::Loadout::for_account(catalog.pool("p").unwrap(), account).is_none());
        assert_eq!(
            super::logins::login_accounts(catalog.pools()).len(),
            1,
            "the renewal round takes it"
        );

        let keyed = pool_of("secret = \"mine\"").unwrap();
        let account = keyed.pool("p").unwrap().get("a").unwrap();
        assert!(!account.signs_in(), "a secret is the default source");
        assert_eq!(
            account.provided().unwrap().credentials_source(),
            super::CredentialsSource::Secret
        );
        assert!(!account.keeps_login_files());
        assert!(super::logins::login_accounts(keyed.pools()).is_empty());
        assert!(pool_of("credentials = \"secret\"").is_ok());
    }

    #[test]
    fn a_sign_in_account_takes_no_secret_no_files_and_only_the_sources_there_are() {
        for extra in [
            "credentials = \"sign-in\"\nsecret = \"mine\"",
            "credentials = \"sign-in\"\nfiles = [\"auth.json\"]",
        ] {
            let why = pool_of(extra).expect_err(extra);
            assert!(why.contains("sign-in"), "{why}");
        }
        let why = pool_of("credentials = \"keyring\"").unwrap_err();
        assert!(why.contains("not secret or sign-in"), "{why}");
        let own = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[pool.p]\nhandler = \"claude\"\n[pool.p.account.a]\nkind = \"claude-oauth-token\"\ncredentials = \"sign-in\"\n",
        )
        .unwrap_err()
        .to_string();
        assert!(own.contains("harness's own"), "{own}");
    }

    #[test]
    fn loadout_types_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<LoadoutCatalog>();
    }
}
