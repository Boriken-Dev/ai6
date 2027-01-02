//! The bootstrap file: what a process needs before it can reach its configuration provider.
//!
//! One file, `ai6.cfg` ([`Bootstrap`]), serves every program on a host or for a user: a Station
//! and the `ai6` command read `[station]`, Universal Exports its part of `[unex]`, `ai6ctl` and a
//! Station the rest of `[unex]`, and they share `[provider]` and `[registry]`. Outer Office reads
//! `[unex]` and `[oo]`, which no Rust program reads. A file holds only what starting needs: where
//! the configuration provider and the Registry are, the passwords to reach them, this host's
//! state, identity and secrets directories, its listeners, and how it checks the provider
//! libraries it loads. Everything else is a record in the configuration provider.
//!
//! The file is found by [`SearchPath`]: a path given on the command line, else the environment
//! variable naming one, else the user's then the system's configuration directory. The first file
//! found is the only one read; files are never merged, and with none every key takes its default.
//! The working directory is never searched.
//!
//! The format follows the extension ([`format`](mod@format)). Unknown keys are refused, by every
//! program, and each program says when a key it needs is missing. A relative path in the file is
//! relative to the file's directory. Secrets are [`SecretRef`]s, never values the file must hold.

pub mod format;
pub mod local_token;
pub mod oo;
pub mod public;

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use guatiao::schema::KindBuilder;
use guatiao::{Alloc, FromValue, Map, MapError, Schema, ToValue, TryAsMut, Value, ValueError};
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;
use zeroize::Zeroizing;

use crate::backoff::Backoff;
use crate::bounds::Seconds;
#[cfg(feature = "sqlite")]
use crate::directorates::m::config::{FileProvider, HeldRecords};
use crate::directorates::q::secret_kind::{self, SecretFields, SecretSource};
use crate::directorates::registry::bona_fides::PluginProfile;

use self::format::Format;

/// The bootstrap file.
pub const FILE_NAME: &str = "ai6.cfg";
/// The environment variable naming the bootstrap file.
pub const CONFIG_ENV: &str = "AI6_CONFIG";
/// The listener a Station uses when its bootstrap file names none.
pub const DEFAULT_LISTEN: SocketAddr = SocketAddr::V4(std::net::SocketAddrV4::new(
    std::net::Ipv4Addr::LOCALHOST,
    7081,
));
/// How often a Station checks its configuration provider for changes when the file says
/// nothing.
pub const DEFAULT_POLL: Duration = Duration::from_secs(5);
/// The fewest bytes a reverse-proxy secret holds unless the file says otherwise.
pub const DEFAULT_PROXY_SECRET_MIN_BYTES: u64 = 32;
/// The fewest bytes a one-time code sealing key holds unless the file says otherwise.
pub const DEFAULT_FACTOR_KEY_MIN_BYTES: u64 = 32;
/// The loopback listener Universal Exports uses when its bootstrap file names none.
pub const DEFAULT_UNEX_LISTEN: SocketAddr = SocketAddr::V4(std::net::SocketAddrV4::new(
    std::net::Ipv4Addr::LOCALHOST,
    7082,
));

/// Why a bootstrap file could not be found or read.
#[non_exhaustive]
#[derive(Debug)]
pub struct BootstrapError {
    kind: io::ErrorKind,
    message: String,
}

impl BootstrapError {
    fn new(kind: io::ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    fn invalid(path: &Path, message: impl fmt::Display) -> Self {
        Self::new(
            io::ErrorKind::InvalidData,
            format!("{}: {message}", path.display()),
        )
    }

    /// `NotFound` for a named file that does not exist or a directory that cannot be
    /// determined, `InvalidData` for a file that is not acceptable, else the I/O error's kind.
    pub fn kind(&self) -> io::ErrorKind {
        self.kind
    }
}

impl fmt::Display for BootstrapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for BootstrapError {}

impl From<BootstrapError> for io::Error {
    fn from(error: BootstrapError) -> Self {
        io::Error::new(error.kind, error.message)
    }
}

/// The file in the pages directory that holds the key page cookies and view tokens are signed
/// with, when `[unex] pages_key` names none.
pub const PAGES_KEY_FILE: &str = ".key";

/// A key the gateway keeps: the secret that holds it, and whether `ai6.cfg` names it. One it does
/// not name is the file at the place earlier releases kept it, read through the `file` provider.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayKey {
    /// The secret that holds the key.
    pub reference: SecretRef,
    /// Whether the configuration names it. Beyond loopback the gateway makes no key at start: it
    /// stops at one it cannot find, named or not, and `universal-exports config make-keys` makes a
    /// named one. A gateway on loopback with no `[unex] station_token` makes each one it does not
    /// find, for its owner alone.
    pub named: bool,
}

impl GatewayKey {
    fn of(named: &Option<SecretRef>, default_file: PathBuf) -> Self {
        match named {
            Some(reference) => Self::named(reference.clone()),
            None => Self::unnamed_file(default_file),
        }
    }

    /// The secret `reference`, which the configuration names.
    #[must_use]
    pub fn named(reference: SecretRef) -> Self {
        Self {
            reference,
            named: true,
        }
    }

    /// The file at `path`, which the configuration does not name.
    #[must_use]
    pub fn unnamed_file(path: impl AsRef<Path>) -> Self {
        Self {
            reference: SecretRef::file(path.as_ref().to_string_lossy()),
            named: false,
        }
    }

    /// The file when the key is held by the `file` provider.
    pub fn file(&self) -> Option<PathBuf> {
        match &self.reference {
            SecretRef::Provider(source) if source.provider == "file" => {
                Some(PathBuf::from(&source.key))
            }
            _ => None,
        }
    }
}

/// A reference to a secret, never the secret: the one shape every setting that holds a secret
/// takes.
///
/// Written `{ provider = "NAME", key = "KEY", ..fields }`: a provider (a loaded one, or an
/// instance, `[secret_provider.<name>]`), the secret's key there and whatever further fields that
/// provider declares, flat beside them. Or `{ secret = "NAME" }`: a `[secret.<name>]` of the
/// configuration provider, where something reads it after the configuration provider is reached.
///
/// `file`, `env` and `inline` are built in, so a bootstrap file reads them before anything
/// loads: `{ provider = "file", key = "PATH" }`, `{ provider = "env", key = "NAME" }`,
/// `{ provider = "inline", value = "…" }`. A file is the strongest; an environment variable is
/// inherited by every process the reader starts, and an inline value sits in a file people copy
/// and commit, so a policy reports both (the `bootstrap` section).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretRef {
    /// A provider, its key and its fields.
    Provider(SecretSource),
    /// A `[secret.<name>]`, by name.
    Named(String),
}

impl SecretRef {
    /// The secret `key` of the built-in `file` provider.
    pub fn file(key: impl Into<String>) -> Self {
        Self::Provider(SecretSource::new("file", key))
    }

    /// The environment variable `name`, through the built-in `env` provider.
    pub fn env(name: impl Into<String>) -> Self {
        Self::Provider(SecretSource::new("env", name))
    }

    /// A `file` reference resolved against `dir` when its key is relative; other forms unchanged.
    #[must_use]
    pub fn relative_to(self, dir: &Path) -> Self {
        match self {
            Self::Provider(mut source)
                if source.provider == "file" && Path::new(&source.key).is_relative() =>
            {
                source.key = dir.join(&source.key).to_string_lossy().into_owned();
                Self::Provider(source)
            }
            other => other,
        }
    }

    /// The value, read by a built-in provider. A file's one trailing newline (`\n` or `\r\n`) is
    /// dropped.
    ///
    /// # Errors
    ///
    /// `NotFound` for a file or variable that does not exist, `InvalidData` for an empty value
    /// or one that is not UTF-8, `Unsupported` for another provider or a `[secret.<name>]`,
    /// which nothing reads before the configuration provider is reached. The message names the
    /// file, variable or provider, never the value.
    pub fn read(&self) -> io::Result<Zeroizing<String>> {
        let source = match self {
            Self::Provider(source) => source,
            Self::Named(name) => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!(
                        "the secret {name:?} is a [secret.<name>] of the configuration provider, \
                         which is not read yet; name its provider here"
                    ),
                ));
            }
        };
        if let Some(refused) = secret_kind::builtin_fields_check(&source.provider, &source.fields) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, refused));
        }
        let read = match source.provider.as_str() {
            "file" => secret_kind::read_file(None, &source.key),
            "env" => secret_kind::read_env(&source.key),
            "inline" => secret_kind::read_inline(&source.fields),
            other => Err((
                io::ErrorKind::Unsupported,
                format!(
                    "the secret provider {other:?} is not built in (file, env, inline), and this \
                     secret is read before any other loads"
                ),
            )),
        };
        read.map_err(|(kind, message)| io::Error::new(kind, message))
    }

    /// Where the value comes from, for messages: the file, variable or provider, never the value.
    pub fn describe(&self) -> String {
        match self {
            Self::Provider(source) => match source.provider.as_str() {
                "file" => format!("the secret file {}", source.key),
                "env" => format!("the environment variable {}", source.key),
                "inline" => "the inline secret".to_owned(),
                other => format!("the secret {:?} of provider {other:?}", source.key),
            },
            Self::Named(name) => format!("the secret {name:?}"),
        }
    }
}

/// How a file names a secret held by a provider.
#[derive(ToValue, FromValue, Schema)]
struct SecretAtProvider {
    /// A loaded provider (`file`, `env` and `inline` are built in) or a `[secret_provider.<name>]`.
    #[schema(title = "Provider")]
    provider: String,
    /// The secret at the provider: a path for `file`, relative to the file that names it; a
    /// variable for `env`. Default: none, for a provider such as `inline` that needs none.
    #[schema(title = "Key")]
    key: Option<String>,
}

/// How a file names a `[secret.<name>]`.
#[derive(ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
struct SecretByName {
    /// The `[secret.<name>]` it reads.
    #[schema(title = "Secret")]
    secret: String,
}

const SECRET_WRITTEN: &str = "a secret: { provider = \"NAME\", key = \"KEY\" } with that \
                              provider's fields beside them, or { secret = \"NAME\" }";

impl ToValue for SecretRef {
    /// The reference as a file names it. An inline secret is refused: nothing written from a
    /// [`Bootstrap`] holds a value.
    fn to_value_in(&self, alloc: Alloc) -> Result<Value, ValueError> {
        match self {
            Self::Named(name) => SecretByName {
                secret: name.clone(),
            }
            .to_value_in(alloc),
            Self::Provider(source) if source.provider == "inline" => {
                Err(ValueError::Unrepresentable)
            }
            Self::Provider(source) => {
                let mut map = source
                    .fields
                    .to_map_in(alloc)
                    .map_err(|_| ValueError::Unrepresentable)?;
                map.try_set("provider", source.provider.to_value_in(alloc)?)?;
                if !source.key.is_empty() {
                    map.try_set("key", source.key.to_value_in(alloc)?)?;
                }
                Ok(map.into())
            }
        }
    }
}

impl FromValue for SecretRef {
    fn from_value(value: &Value) -> Result<Self, MapError> {
        let refused = || MapError::bad_value(SECRET_WRITTEN);
        let map = <&guatiao::Map>::try_from(value).map_err(|_| refused())?;
        if map.contains_key("secret") {
            let SecretByName { secret } = SecretByName::from_value(value).map_err(|_| refused())?;
            return if secret.trim().is_empty() {
                Err(refused())
            } else {
                Ok(Self::Named(secret))
            };
        }
        let text = |key: &str| -> Result<Option<String>, MapError> {
            match map.get(key) {
                None => Ok(None),
                Some(field) => <&str>::try_from(field)
                    .map(|text| Some(text.to_owned()))
                    .map_err(|_| refused()),
            }
        };
        let provider = text("provider")?
            .filter(|provider| !provider.trim().is_empty())
            .ok_or_else(refused)?;
        let key = text("key")?.unwrap_or_default();
        let mut fields = guatiao::Map::new_in(guatiao::Alloc::wiping());
        for entry in map.iter() {
            let name = entry.key();
            if name == "provider" || name == "key" {
                continue;
            }
            if secret_kind::RESERVED_FIELDS.contains(&name) {
                return Err(refused());
            }
            let field = entry
                .value()
                .clone_in(guatiao::Alloc::wiping())
                .map_err(|_| refused())?;
            fields.set(name, field);
        }
        let source = SecretSource {
            provider,
            key,
            fields: SecretFields::new(&fields).map_err(|_| refused())?,
        };
        let builtin_key_ok = match source.provider.as_str() {
            "file" => !source.key.trim().is_empty(),
            "env" => is_variable_name(&source.key),
            _ => true,
        };
        if !builtin_key_ok
            || secret_kind::builtin_fields_check(&source.provider, &source.fields).is_some()
        {
            return Err(refused());
        }
        Ok(Self::Provider(source))
    }
}

impl Schema for SecretRef {
    fn kind(alloc: Alloc) -> KindBuilder {
        KindBuilder::union_in(
            alloc,
            vec![SecretAtProvider::kind(alloc), SecretByName::kind(alloc)],
        )
    }
}

fn is_variable_name(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && characters.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

/// `[provider]`: where the configuration provider is and how it is opened. Its limits on what it
/// reads are the `registry` record's `provider` table.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct ProviderSettings {
    /// A configuration directory, `sqlite:PATH` or a `postgres://` URL. Default: `ai6.db` beside the
    /// bootstrap file, or the directory holding that file when it holds records or what may be one;
    /// with no such file, the same in the user's configuration directory.
    #[schema(title = "Where the configuration provider is", destination)]
    pub location: Option<String>,
    /// The database password, when the location needs one and gives none. Default: none.
    #[schema(title = "Database password", sensitive)]
    pub password: Option<SecretRef>,
    /// Seconds between checks for changes; 0 turns reloading off. Default: 5.
    #[schema(title = "Between checks for changes")]
    pub poll: Option<Seconds>,
    /// Seconds before the first new attempt to open the configuration provider or the Registry at
    /// start, when one cannot be reached. Default: 1; 0 tries again at once.
    #[schema(title = "First wait before opening again", format = "seconds")]
    pub retry_first: Option<Seconds>,
    /// What each wait is multiplied by after a failed attempt. Default: 2.
    #[schema(title = "Growth of the wait between attempts")]
    pub retry_factor: Option<f64>,
    /// Seconds the wait stops growing at. Default: 60.
    #[schema(title = "Longest wait between attempts", format = "seconds")]
    pub retry_longest: Option<Seconds>,
    /// Seconds to keep trying from the first failure before the Station exits with the last
    /// error; 0 exits at the first failure. Default: none, and it tries until it opens or is
    /// stopped. A refusal retrying cannot fix (a malformed location, a failed certificate check, a
    /// wrong password) exits at once whatever this says.
    #[schema(title = "How long to keep trying to open", format = "seconds")]
    pub retry_for: Option<Seconds>,
}

/// How a Station keeps trying to open its configuration provider and Registry at start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StartRetry {
    waits: Backoff,
    keep_trying_for: Option<Duration>,
}

impl StartRetry {
    /// The first wait when the file says nothing.
    pub const DEFAULT_FIRST: Duration = Duration::from_secs(1);
    /// The growth of the wait when the file says nothing.
    pub const DEFAULT_FACTOR: f64 = 2.0;
    /// The longest wait when the file says nothing.
    pub const DEFAULT_LONGEST: Duration = Duration::from_secs(60);

    /// Retries with these waits, giving up `keep_trying_for` after the first failure; `None` never
    /// gives up. `factor` is finite and not negative.
    pub fn new(
        first: Duration,
        factor: f64,
        longest: Duration,
        keep_trying_for: Option<Duration>,
    ) -> Result<Self, String> {
        if !factor.is_finite() || factor < 0.0 {
            return Err(format!(
                "[provider] retry_factor must be a finite number, not negative, not {factor}"
            ));
        }
        Ok(Self {
            waits: Backoff::new(first, factor, longest),
            keep_trying_for,
        })
    }

    /// The wait before the next attempt after `failures` failed attempts and `waited` of waiting
    /// so far, or `None` when the time to keep trying is spent.
    pub fn wait_after(&self, failures: u32, waited: Duration) -> Option<Duration> {
        let wait = self.waits.wait_after(failures);
        match self.keep_trying_for {
            Some(limit) if waited >= limit => None,
            // The last wait ends at the limit, not past it.
            Some(limit) => Some(wait.min(limit - waited)),
            None => Some(wait),
        }
    }
}

/// `[registry]`: where the shared Registry is and how it is opened. What it keeps and accepts is the
/// `registry` record.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct RegistrySettings {
    /// A directory, `sqlite:PATH` or a `postgres://` URL. Default: the provider's database
    /// when the provider is SQL, else `registry` in the reading program's state directory.
    #[schema(title = "Where the Registry is", destination)]
    pub location: Option<String>,
    /// The database password, when the location needs one and gives none. Default: the
    /// provider's, when the Registry is the provider's database.
    #[schema(title = "Database password", sensitive)]
    pub password: Option<SecretRef>,
    /// Seconds the Headquarters lease lasts between renewals; a PostgreSQL statement, lock wait
    /// and idle transaction end after a quarter of it, a connection attempt after a sixth.
    /// Default: 60.
    #[schema(title = "Headquarters lease")]
    pub headquarters_lease: Option<Seconds>,
    /// Seconds a SQLite connection waits for another's lock. Default: 30.
    #[schema(title = "SQLite lock wait")]
    pub sqlite_busy_timeout: Option<Seconds>,
    /// Connections one database keeps, at least 1. The Registry and the configuration provider
    /// share the database when their locations name the same one. Default: 2.
    #[schema(title = "Database connections")]
    pub pool_size: Option<u32>,
    /// Seconds a PostgreSQL statement may run. Default: a quarter of the Headquarters lease.
    #[schema(title = "Longest statement")]
    pub statement_timeout: Option<Seconds>,
    /// Seconds a PostgreSQL statement waits for a lock. Default: a quarter of the Headquarters
    /// lease.
    #[schema(title = "Longest wait for a lock")]
    pub lock_timeout: Option<Seconds>,
    /// Seconds PostgreSQL leaves a transaction open and idle. Default: a quarter of the
    /// Headquarters lease.
    #[schema(title = "Longest idle transaction")]
    pub idle_in_transaction_timeout: Option<Seconds>,
    /// Seconds a call waits for a free connection; 0 waits as long as it takes. Default: 0.
    #[schema(title = "Longest wait for a connection")]
    pub checkout_timeout: Option<Seconds>,
}

/// `[station.identity]`: where this host keeps its certificate identity and pinned peers.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct IdentitySettings {
    /// The directory holding `identity.pem` and `peers/`. Default: the state directory.
    #[schema(title = "Identity directory", format = "folder-path")]
    pub dir: Option<PathBuf>,
}

/// `[station.plugins]` and `[unex.plugins]`: the provider libraries a program loads, and how it
/// checks them.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct PluginSettings {
    /// Directories or library files to scan for providers. Default, when none is set: the
    /// directory of the running program and `../lib/ai6` beside it, each only where it exists. A
    /// set list replaces that default.
    #[schema(title = "Where to look for providers")]
    #[map(default)]
    pub paths: Vec<PathBuf>,
    /// How a library is checked. Default: `strict` with a pin set, `report` without.
    #[schema(title = "How libraries are checked")]
    pub profile: Option<PluginProfile>,
}

/// `[station.secrets]`: where the Station's own secret backend reads values.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SecretSettings {
    /// The directory a relative secret file is read from. Default: `secrets` beside the
    /// bootstrap file, else in the user's configuration directory.
    #[schema(title = "Secrets directory", format = "folder-path")]
    pub dir: Option<PathBuf>,
}

/// `[station]`: what a Station and the `ai6` command need of this host.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct StationSettings {
    /// The Station's ID in the shared Registry. Default: the one kept in the state directory,
    /// made up on first start.
    #[schema(title = "Station ID")]
    pub id: Option<String>,
    /// Where the Station keeps its state. Default: the platform's state directory.
    #[schema(title = "State directory", format = "folder-path")]
    pub state_dir: Option<PathBuf>,
    /// The Station's private listener. Default: 127.0.0.1:7081.
    #[schema(title = "Listener")]
    pub listen: Option<SocketAddr>,
    /// `[station.plugins]`.
    #[schema(title = "Provider libraries")]
    #[map(default)]
    pub plugins: PluginSettings,
    /// `[station.identity]`.
    #[schema(title = "Certificate identity")]
    #[map(default)]
    pub identity: IdentitySettings,
    /// `[station.secrets]`.
    #[schema(title = "Secrets")]
    #[map(default)]
    pub secrets: SecretSettings,
    /// `[station.peers]`.
    #[schema(title = "Other Stations")]
    #[map(default)]
    pub peers: PeerSettings,
    /// `[station.node]`.
    #[schema(title = "Bohío node")]
    #[map(default)]
    pub node: NodeBootstrap,
}

/// `[station.node]`: what this host's own file decides about its Bohío node. The Registry cannot
/// change it, which is why it is not in the `station` record's `[node]` table.
#[non_exhaustive]
#[derive(Debug, Clone, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct NodeBootstrap {
    /// The Stations this node accepts as Headquarters: when any is named, a Station is
    /// Headquarters here only when it is named, its certificate marks it Headquarters-eligible and
    /// it holds the lease. The owner chooses it for each host. Default: none named, so
    /// `headquarters_any` decides.
    #[schema(title = "Headquarters Stations")]
    #[map(default)]
    pub headquarters: Vec<String>,
    /// With no Station named in `headquarters`: whether every Station whose certificate a pinned
    /// root marked Headquarters-eligible (`ai6 secret-trust certify-station --headquarters`) and
    /// that holds the lease is Headquarters here. A writer of the Registry cannot make a Station
    /// eligible, so it cannot make itself Headquarters. Off, no Station is Headquarters here
    /// unless named. Default: yes.
    #[schema(title = "Any eligible Station is Headquarters")]
    #[map(default = NodeBootstrap::default().headquarters_any)]
    pub headquarters_any: bool,
    /// Whether `ai6 serve` serves this host's node on its own threads when no `ai6 theater serve`
    /// holds the node lock. Default: yes, so a Station has a node: it makes a node key, keeps
    /// a link to Universal Exports and publishes its node record (no listening port unless `[node]
    /// listen` names one). Off, a Station serves no node until `ai6 theater serve` runs on the host.
    #[schema(title = "Serve the node in the Station")]
    #[map(default = NodeBootstrap::default().in_process)]
    pub in_process: bool,
}

impl Default for NodeBootstrap {
    fn default() -> Self {
        Self {
            headquarters: Vec::new(),
            headquarters_any: true,
            in_process: true,
        }
    }
}

/// `[station.peers]`: where this Station listens for other Stations. A Station listens for
/// Stations nowhere unless `listen` is set; pairing modes, lifetimes and connection limits are
/// the `station` record's `[peers]` table.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct PeerSettings {
    /// Where this Station listens for other Stations, over TLS on one port: `ai6-station/1` for
    /// those it has accepted, and the pairing exchange for those that are joining. Default: none.
    #[schema(title = "Listener for other Stations")]
    pub listen: Option<SocketAddr>,
}

/// `[unex.access]`: who is chief before any record is read.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct AccessSettings {
    /// Subjects (`account:<name>`, `person:<id>`, `group:<name>`) that are always chief, whatever
    /// the access policy says: host access is already the trust root. None of them can be
    /// removed through the API.
    #[schema(title = "Always chief")]
    #[map(default)]
    pub chief: Vec<String>,
}

/// `[unex.pages]`: pages are kept in a directory (so remembered ones outlive a restart) and
/// served under `/pages/` on the API's origin unless they have an origin of their own. Quotas and
/// options are the roster's `[assistant.pages]`.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct PagesSettings {
    /// Where pages are kept. Default: `pages` in the gateway's state directory.
    #[schema(title = "Pages directory", format = "folder-path")]
    pub dir: Option<PathBuf>,
    /// The pages' own origin, such as `https://pages.example.net`, served by a second
    /// listener that holds only page routes. Default: none, so pages share the API's origin by
    /// design, and nothing is logged about it.
    #[schema(title = "The pages' own origin")]
    pub origin: Option<String>,
    /// The loopback address of that second listener. Default: 127.0.0.1:7083.
    #[schema(title = "The pages' own listener")]
    pub listen: Option<SocketAddr>,
}

/// `[unex.tls]`: TLS the gateway serves itself. Its listener asks each client for a certificate
/// and admits one without; the certificate counts only under the pages' base, through the `unex`
/// record's `page_authenticator`, never for `/v1`.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct UnexTlsSettings {
    /// A PEM file of the gateway's certificate and its chain. Default: none; the gateway serves
    /// plain HTTP for a reverse proxy, and with `key` both are needed.
    #[schema(title = "The gateway's certificate", format = "file-path")]
    pub certificate: Option<PathBuf>,
    /// A PEM file of the certificate's private key. Default: none.
    #[schema(title = "The certificate's key", format = "file-path")]
    pub key: Option<PathBuf>,
}

/// `[unex.link]`: how Stations may dial the link they hold to the gateway. The WebSocket on the
/// gateway's own listener is always offered; this adds a transport, which `GET /v1/links` then
/// lists first.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct UnexLinkSettings {
    /// The UDP address the gateway also listens on for Station links over WebTransport. Needs
    /// `[unex.tls]`, and UDP forwarding from the public origin's host to this address's port.
    /// Default: none, no UDP port is opened, and Stations dial the WebSocket.
    #[schema(title = "Station links over WebTransport")]
    pub webtransport: Option<SocketAddr>,
}

/// The default address of the pages' own listener.
pub const DEFAULT_PAGES_LISTEN: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 7083);

/// When Outer Office signs in by itself with the Kerberos ticket the person's computer holds.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
pub enum SignInByTicket {
    /// Once when the sign-in page opens, and in a browser not again after a refusal until the
    /// button has worked.
    #[default]
    #[map(rename = "auto")]
    Auto,
    /// As `auto`, but only where the button has worked before.
    #[map(rename = "after_success")]
    AfterSuccess,
    /// Never, and the page has no button for it.
    #[map(rename = "off")]
    Off,
}

impl SignInByTicket {
    /// The word a file spells it with.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::AfterSuccess => "after_success",
            Self::Off => "off",
        }
    }
}

/// `[unex]`: where Universal Exports is, for its clients, and how it runs, for itself.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct UnexSettings {
    /// Universal Exports' origin, where a Station publishes and `ai6ctl` and Outer Office connect.
    /// Unset, a Station publishes nothing and `ai6ctl` tries its loopback default. Default: none.
    #[schema(
        title = "Universal Exports' origin",
        format = "uri",
        destination = "origin"
    )]
    pub url: Option<String>,
    /// A PEM file of certificate authorities its clients trust for Universal Exports besides the
    /// public roots. Default: the public roots alone.
    #[schema(
        title = "More certificate authorities to trust",
        format = "file-path",
        destination
    )]
    pub ca_file: Option<PathBuf>,
    /// The operator CLI's client certificate selection: auto, none, a thumbprint or subject
    /// query. The private key stays in the operating system's keystore. Default: auto, a sole
    /// certificate whose issuer the server asks for.
    #[schema(title = "Operator CLI client certificate")]
    pub client_cert: Option<String>,
    /// When Outer Office signs in by itself with the Kerberos ticket the person's computer
    /// holds, where the gateway takes one: `auto` tries once when the sign-in page opens,
    /// `after_success` only where the page's button has worked before, `off` never, and shows
    /// no button. Default: `auto`.
    #[schema(title = "Sign in with the computer's ticket")]
    pub negotiate: Option<SignInByTicket>,
    /// The Kerberos service `ai6ctl --negotiate` and Outer Office on Windows ask a ticket for,
    /// `HTTP/NAME`. A browser chooses its own. Default: `HTTP/` and the host of `url` as it is
    /// written, no DNS alias followed.
    #[schema(title = "Universal Exports' Kerberos service")]
    pub spn: Option<String>,
    /// The credential of the Station channel: a Station publishes with it, and Universal Exports
    /// accepts it. `ai6ctl` never reads it. Default: none. A gateway that listens on loopback
    /// then makes one in its state directory, for its owner alone, and a Station of the same user
    /// on the host reads it from there; a Station elsewhere publishes nothing, and a gateway
    /// beyond loopback refuses to start.
    #[schema(title = "Station channel credential", sensitive)]
    pub station_token: Option<SecretRef>,
    /// The loopback address it listens on, behind the HTTPS reverse proxy. Default: 127.0.0.1:7082.
    #[schema(title = "Gateway listener")]
    pub listen: Option<SocketAddr>,
    /// The public HTTPS origin browsers reach it at. Default: `http://` and the listener's address
    /// on loopback; `universal-exports` beyond loopback refuses to start without it.
    #[schema(title = "Public origin", format = "uri")]
    pub public_origin: Option<String>,
    /// What a trusted reverse proxy sends in `X-AI6-Proxy-Secret`, when it asserts who is
    /// signed in. Default: none, and no reverse-proxy identity is accepted.
    #[schema(title = "Reverse-proxy secret", sensitive)]
    pub proxy_secret: Option<SecretRef>,
    /// The fewest bytes the reverse-proxy secret may hold; a smaller value accepts a shorter secret.
    /// Default: 32.
    #[schema(title = "Shortest reverse-proxy secret", format = "bytes")]
    pub proxy_secret_min_bytes: Option<u64>,
    /// The key every gateway sharing a Registry seals one-time code secrets with, so the
    /// database holds none in the clear. Default: none, and no one-time code factor can be set
    /// up or checked. Changing it invalidates every enrolled factor.
    #[schema(title = "One-time code sealing key", sensitive)]
    pub factor_key: Option<SecretRef>,
    /// The fewest bytes `factor_key` may hold; a shorter key seals nothing, so no factor can be
    /// set up, and a lower floor accepts a shorter key. Default: 32.
    #[schema(title = "Shortest one-time code sealing key", format = "bytes")]
    pub factor_key_min_bytes: Option<u64>,
    /// Where it keeps its state: verified copies of provider libraries, and the Registry when
    /// nothing else names one. Default: the platform's state directory.
    #[schema(title = "Gateway state directory", format = "folder-path")]
    pub state_dir: Option<PathBuf>,
    /// The key the gateway proves itself with to the relays of people's own agents (Noise, the PEM
    /// text of a PKCS#8 key), a reference to the secret that holds it. Gateways that serve the
    /// agent link behind one address must share it, or each relay must pin the gateway it dials.
    /// Default: the `file` provider's `moneypenny/agent-link-identity` in the gateway's state
    /// directory. Beyond loopback, a key neither named here nor present there stops the start, and
    /// so does a named one its provider does not hold, until `universal-exports config make-keys`
    /// makes it; a gateway on loopback with no `station_token` makes it, for its owner alone.
    #[schema(title = "The gateway's key for agent links", sensitive)]
    pub agent_link_identity: Option<SecretRef>,
    /// The key file every gateway sharing a Registry seals what it mails with, so the database
    /// holds no bearer or secret of a person in the clear. Made the first time, readable by its
    /// owner alone; gateways behind one address must share it, or a gateway cannot open what
    /// another sealed. Default: `relay-key` in the gateway's state directory.
    #[schema(
        title = "The gateway's key for mail between gateways",
        format = "file-path"
    )]
    pub relay_key: Option<PathBuf>,
    /// The Noise key used on browser links (the PEM text of a PKCS#8 key), a reference to the
    /// secret that holds it. Replicas behind one origin share this key. Default: the `file`
    /// provider's `browser-link-identity` in the gateway's state directory. Beyond loopback, a key
    /// neither named here nor present there stops the start, and so does a named one its provider
    /// does not hold, until `universal-exports config make-keys` makes it; a gateway on loopback
    /// with no `station_token` makes it, for its owner alone.
    #[schema(title = "The gateway's key for browser links", sensitive)]
    pub browser_link_identity: Option<SecretRef>,
    /// The key that signs page cookies and view tokens (32 random bytes, written as base64), a
    /// reference to the secret that holds it. Gateways serving one set of pages share it. Default:
    /// the 32 bytes of the file `.key` in the pages directory. Beyond loopback, a key neither named
    /// here nor present there stops the start, and so does a named one its provider does not hold,
    /// until `universal-exports config make-keys` makes it; a gateway on loopback with no
    /// `station_token` makes it, for its owner alone.
    #[schema(title = "The key for page cookies and view tokens", sensitive)]
    pub pages_key: Option<SecretRef>,
    /// Offer WebTransport for browser links. Default: false, with links on WebSocket.
    /// Requires the gateway's TLS certificate and UDP forwarding from the public HTTPS origin.
    #[schema(title = "Offer WebTransport to browsers")]
    #[map(default)]
    pub webtransport: bool,
    /// UDP address for WebTransport. Default: the gateway listener's address and port.
    #[schema(title = "WebTransport listener")]
    pub webtransport_listen: Option<SocketAddr>,
    /// `[unex.plugins]`.
    #[schema(title = "Provider libraries")]
    #[map(default)]
    pub plugins: PluginSettings,
    /// `[unex.access]`.
    #[schema(title = "Host access")]
    #[map(default)]
    pub access: AccessSettings,
    /// `[unex.pages]`: where the pages Moneypenny publishes are kept and served from.
    #[schema(title = "Moneypenny's pages")]
    #[map(default)]
    pub pages: PagesSettings,
    /// `[unex.tls]`: the gateway on TLS of its own, with no reverse proxy in front.
    #[schema(title = "The gateway's own TLS")]
    #[map(default)]
    pub tls: UnexTlsSettings,
    /// `[unex.link]`: the transports Stations dial their link on.
    #[schema(title = "Station links")]
    #[map(default)]
    pub link: UnexLinkSettings,
    /// `[unex.liaison]`: A2A for agents outside AI6.
    #[schema(title = "Liaison")]
    #[map(default)]
    pub liaison: LiaisonSettings,
}

/// `[unex.liaison]`: Liaison serves A2A 1.0 to agents outside AI6, over proven agentic-peer
/// links and on the gateway's `/v1/a2a`. A2A is a Cable's wire format there: a peer's message is a
/// Cable to one AI6 Agent or an Operation's role, through the Cable relay with its grants, quotas
/// and audit, and never a Mission or a brief; a Cable to `a2a:<peer>` leaves as A2A.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct LiaisonSettings {
    /// The address its link listener binds: `wss://` with `[unex.tls]`, else `ws://`. Default:
    /// none, and Liaison is off.
    #[schema(title = "Link listener")]
    pub listen: Option<SocketAddr>,
    /// The key the gateway proves itself with to peers (Noise, the PEM text of a PKCS#8 key), a
    /// reference to the secret that holds it. Default: the `file` provider's `liaison/identity` in
    /// the gateway's state directory. Beyond loopback, a key neither named here nor present there
    /// stops the start, and so does a named one its provider does not hold, until
    /// `universal-exports config make-keys` makes it; a gateway on loopback with no
    /// `[unex] station_token` makes it, for its owner alone.
    #[schema(title = "The gateway's link key", sensitive)]
    pub identity: Option<SecretRef>,
    /// Seconds between looks at the Registry: while an operation waits for a reply, and for
    /// Cables to a peer. Default: 1.
    #[schema(title = "Look for replies every", format = "seconds")]
    pub poll: Option<f64>,
    /// Links served at once, proven or still proving; one more is closed at once. Default: 64.
    #[schema(title = "Links at once")]
    pub max_links: Option<u64>,
    /// Lets a `ws://` listener bind, and a peer's `ws://` url be dialed, beyond loopback, with no
    /// TLS. Nothing then hides the link from the network, though its own proof
    /// still seals it. Default: false.
    #[schema(title = "Plain listener beyond loopback")]
    pub plain_beyond_loopback: Option<bool>,
    /// `[unex.liaison.peer.<name>]`: each peer paired with this gateway, by a name of letters,
    /// digits, `-` and `_`. Default: none, and nobody is admitted.
    #[schema(title = "Peers")]
    #[map(default)]
    pub peer: std::collections::BTreeMap<String, LiaisonPeerSettings>,
}

/// `[unex.liaison.peer.<name>]`: one agent outside AI6 that may reach it: on a link by proving
/// `id`, or on `/v1/a2a` signed in as `principal`. It acts as `principal`, never as itself: what
/// that principal may not do, it may not ask.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct LiaisonPeerSettings {
    /// Its peer id, `sha256:<hex>` of its key, as its own identity prints it. Default: none; the
    /// peer then reaches Liaison only over HTTP, signed in.
    #[schema(title = "Peer id")]
    pub id: Option<String>,
    /// The AI6 principal it acts as: `person:<id>`, `account:<name>` or `group:<name>`, read
    /// through the Directory. Its `cable.send` decides each message, and its `cable.read` each
    /// read, on the addressee's Operation. Default: none; a peer without one is refused at start.
    #[schema(title = "Acts as")]
    pub principal: Option<String>,
    /// What it may write to: `agent:<operation>/<agent>` and `role:<operation>/<role>`.
    /// Default: none.
    #[schema(title = "Addressees")]
    #[map(default)]
    pub addressees: Vec<String>,
    /// Whether it may open A2A on its link; false keeps it paired and refuses its A2A streams.
    /// Default: true.
    #[schema(title = "May use A2A")]
    pub a2a: Option<bool>,
    /// Where Liaison dials it (`ws://` or `wss://`) to carry Cables sent to `a2a:<name>`, when it
    /// holds no link open to the gateway; needs `id`. Default: none, and such Cables wait for its
    /// link.
    #[schema(title = "Dial at", format = "uri")]
    pub url: Option<String>,
}

/// `ai6.cfg`: what every program on a host or for a user needs before it reaches the
/// configuration provider. Every key has a default, so no file at all is a working configuration
/// for a program that needs no key.
#[non_exhaustive]
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct Bootstrap {
    /// `[provider]`.
    #[schema(title = "Configuration provider")]
    #[map(default)]
    pub provider: ProviderSettings,
    /// `[registry]`.
    #[schema(title = "Registry")]
    #[map(default)]
    pub registry: RegistrySettings,
    /// `[unex]`.
    #[schema(title = "Universal Exports")]
    #[map(default)]
    pub unex: UnexSettings,
    /// `[station]`.
    #[schema(title = "Station")]
    #[map(default)]
    pub station: StationSettings,
    /// The system file of policy limits, a path and nothing more, so this file still only reaches the
    /// Registry. Default: `policies.cfg` beside this file, when it exists.
    #[schema(title = "System policy limits", format = "file-path")]
    pub policies_file: Option<PathBuf>,
    /// `[oo]`: Outer Office's settings ([`oo::OoSettings`]). No Rust program reads them;
    /// [`public`] copies what a web page needs.
    #[schema(title = "Outer Office")]
    #[map(with = oo::as_written, default)]
    // typed-boundary: free-form Outer Office's own `[oo]` settings, passed to its page as written
    pub oo: serde_json::Map<String, serde_json::Value>,
}

impl Located<Bootstrap> {
    /// The system file of policy limits: `policies_file`, else `policies.cfg` in this file's
    /// directory when it exists. `None` is no system layer.
    ///
    /// # Errors
    ///
    /// [`BootstrapError`] when the file exists (or `policies_file` names one that does not) and
    /// does not read: a program starts only with the limits its machine holds.
    pub fn system_policies(
        &self,
    ) -> Result<Option<crate::directorates::m::policies::SystemFile>, BootstrapError> {
        crate::directorates::m::policies::SystemFile::find(
            self.dir(),
            self.value.policies_file.as_deref(),
        )
        .map_err(|error| BootstrapError::new(io::ErrorKind::InvalidData, error.to_string()))
    }

    /// Where the gateway keeps pages: `[unex.pages] dir`, else `pages` in the gateway's state
    /// directory.
    ///
    /// # Errors
    ///
    /// As [`unex_state_dir`](Self::unex_state_dir), when no directory is set.
    pub fn pages_dir(&self) -> Result<PathBuf, BootstrapError> {
        match &self.value.unex.pages.dir {
            Some(dir) => Ok(dir.clone()),
            None => Ok(self.unex_state_dir()?.join("pages")),
        }
    }

    /// The pages' own listener: `[unex.pages] listen`, else [`DEFAULT_PAGES_LISTEN`].
    pub fn pages_listen(&self) -> SocketAddr {
        self.value.unex.pages.listen.unwrap_or(DEFAULT_PAGES_LISTEN)
    }

    /// Liaison's link key: `[unex.liaison] identity`, else the file `liaison/identity` in the
    /// gateway's state directory.
    ///
    /// # Errors
    ///
    /// As [`unex_state_dir`](Self::unex_state_dir).
    pub fn liaison_identity(&self) -> Result<GatewayKey, BootstrapError> {
        let at = self.unex_state_dir()?.join("liaison").join("identity");
        Ok(GatewayKey::of(&self.value.unex.liaison.identity, at))
    }

    /// The key the gateway proves itself with to relays of people's own agents: `[unex]
    /// agent_link_identity`, else the file `moneypenny/agent-link-identity` in the gateway's state
    /// directory.
    ///
    /// # Errors
    ///
    /// As [`unex_state_dir`](Self::unex_state_dir).
    pub fn agent_link_identity(&self) -> Result<GatewayKey, BootstrapError> {
        let at = self
            .unex_state_dir()?
            .join("moneypenny")
            .join("agent-link-identity");
        Ok(GatewayKey::of(&self.value.unex.agent_link_identity, at))
    }

    /// The browser and Station link key: `[unex] browser_link_identity`, else the file
    /// `browser-link-identity` in the gateway's state directory.
    ///
    /// # Errors
    ///
    /// As [`unex_state_dir`](Self::unex_state_dir).
    pub fn browser_link_identity(&self) -> Result<GatewayKey, BootstrapError> {
        let at = self.unex_state_dir()?.join("browser-link-identity");
        Ok(GatewayKey::of(&self.value.unex.browser_link_identity, at))
    }

    /// The key page cookies and view tokens are signed with: `[unex] pages_key`, else the file
    /// [`PAGES_KEY_FILE`] in the pages directory.
    ///
    /// # Errors
    ///
    /// As [`pages_dir`](Self::pages_dir).
    pub fn pages_key(&self) -> Result<GatewayKey, BootstrapError> {
        let at = self.pages_dir()?.join(PAGES_KEY_FILE);
        Ok(GatewayKey::of(&self.value.unex.pages_key, at))
    }

    /// The key file gateways seal their mail with: `[unex] relay_key`, else `relay-key` in the
    /// gateway's state directory.
    ///
    /// # Errors
    ///
    /// As [`unex_state_dir`](Self::unex_state_dir).
    pub fn relay_key(&self) -> Result<PathBuf, BootstrapError> {
        match &self.value.unex.relay_key {
            Some(path) => Ok(path.clone()),
            None => Ok(self.unex_state_dir()?.join("relay-key")),
        }
    }

    /// The gateway's state directory: `[unex] state_dir`, else [`platform_state_dir`].
    ///
    /// # Errors
    ///
    /// `NotFound` when neither is set and the platform's cannot be determined.
    pub fn unex_state_dir(&self) -> Result<PathBuf, BootstrapError> {
        match &self.value.unex.state_dir {
            Some(dir) => Ok(dir.clone()),
            None => platform_state_dir(),
        }
    }

    /// The gateway's Registry, chosen as [`registry_location`](Self::registry_location) is, in
    /// its own state directory.
    ///
    /// # Errors
    ///
    /// As [`unex_state_dir`](Self::unex_state_dir) and
    /// [`provider_location`](Self::provider_location).
    pub fn unex_registry_location(&self) -> Result<String, BootstrapError> {
        registry_location(
            &self.value.registry,
            self.provider_location()?,
            made_for_the_file(&self.value.provider, self.dir(), &self.refused),
            || self.unex_state_dir(),
        )
    }

    /// The gateway's listener: `[unex] listen`, else [`DEFAULT_UNEX_LISTEN`].
    pub fn unex_listen(&self) -> SocketAddr {
        self.value.unex.listen.unwrap_or(DEFAULT_UNEX_LISTEN)
    }

    /// The fewest bytes the reverse-proxy secret may hold: `[unex] proxy_secret_min_bytes`, else
    /// [`DEFAULT_PROXY_SECRET_MIN_BYTES`].
    pub fn proxy_secret_min_bytes(&self) -> u64 {
        self.value
            .unex
            .proxy_secret_min_bytes
            .unwrap_or(DEFAULT_PROXY_SECRET_MIN_BYTES)
    }

    /// The fewest bytes the one-time code sealing key may hold: `[unex] factor_key_min_bytes`,
    /// else [`DEFAULT_FACTOR_KEY_MIN_BYTES`].
    pub fn factor_key_min_bytes(&self) -> u64 {
        self.value
            .unex
            .factor_key_min_bytes
            .unwrap_or(DEFAULT_FACTOR_KEY_MIN_BYTES)
    }
}

fn provider_location(
    provider: &ProviderSettings,
    dir: Option<&Path>,
    refused: &[RefusedField],
) -> Result<String, BootstrapError> {
    if let Some(location) = &provider.location {
        return Ok(location.clone());
    }
    match dir {
        Some(dir) => Ok(file_location(dir, provider, refused)),
        None => platform_config_dir().map(|dir| fresh_location(&dir)),
    }
}

/// What `dir`, which holds the bootstrap file, holds of the directory provider's records, and what
/// it is that leaves this in doubt. A table or field the file has and this release does not know
/// (`refused`) may be a record, or a misspelt `[provider]`; a password there is of some database.
#[cfg(feature = "sqlite")]
fn held_beside(
    dir: &Path,
    provider: &ProviderSettings,
    refused: &[RefusedField],
) -> (HeldRecords, Option<String>) {
    let held = FileProvider::held(dir);
    let doubt = match (&held, refused.first()) {
        (HeldRecords::Unsure(what), _) => Some(what.display().to_string()),
        (HeldRecords::None, Some(field)) => {
            Some(format!("`{}` in {}", field.field, field.file.display()))
        }
        // A password is of a database, which one is what the file forgot.
        (HeldRecords::None, None) if provider.password.is_some() => {
            Some("a `[provider] password` with no location".to_owned())
        }
        _ => None,
    };
    (held, doubt)
}

/// Where the provider is for a bootstrap file that names none: the directory holding the file
/// when it holds records of the directory provider (a person keeps those by hand), or something
/// that may be one, else the database of a fresh install, which a first start can write its seeded
/// records to. A database that is there was made by an earlier start and stays in use, unless
/// family files say otherwise. [`file_location_note`] tells the person of what is in doubt.
#[cfg(feature = "sqlite")]
fn file_location(dir: &Path, provider: &ProviderSettings, refused: &[RefusedField]) -> String {
    let database = dir.join(FRESH_DATABASE);
    let directory = match held_beside(dir, provider, refused) {
        (HeldRecords::Some, _) => true,
        (_, doubt) => doubt.is_some() && !database.is_file(),
    };
    if directory {
        dir.display().to_string()
    } else {
        format!("sqlite:{}", database.display())
    }
}

/// What a person is told when [`file_location`] left something in `dir` unread that may be theirs.
#[cfg(feature = "sqlite")]
fn file_location_note(
    dir: &Path,
    provider: &ProviderSettings,
    refused: &[RefusedField],
) -> Option<String> {
    let database = dir.join(FRESH_DATABASE);
    let (at, file) = (dir.display(), database.display());
    let choose = "name the one you want in `[provider] location` of the bootstrap file";
    match (held_beside(dir, provider, refused), database.is_file()) {
        ((HeldRecords::Some, _), true) => Some(format!(
            "the configuration is the files in {at}; the database {file} beside them is not read: \
             {choose}"
        )),
        ((_, Some(what)), true) => Some(format!(
            "the configuration is in {file}; {what} is not read: {choose}"
        )),
        ((_, Some(what)), false) => Some(format!(
            "the configuration is the directory {at}, which holds no file AI6 reads and is given \
             no first records, since {what} may be meant for it: {choose} (a new install's is \
             `sqlite:{file}`)"
        )),
        _ => None,
    }
}

#[cfg(not(feature = "sqlite"))]
fn file_location_note(_: &Path, _: &ProviderSettings, _: &[RefusedField]) -> Option<String> {
    None
}

#[cfg(not(feature = "sqlite"))]
fn file_location(dir: &Path, _: &ProviderSettings, _: &[RefusedField]) -> String {
    dir.display().to_string()
}

/// Whether the provider's location is the one [`file_location`] made, no `[provider] location`
/// naming it.
fn made_for_the_file(
    provider: &ProviderSettings,
    dir: Option<&Path>,
    refused: &[RefusedField],
) -> bool {
    provider.location.is_none()
        && dir.is_some_and(|dir| file_location(dir, provider, refused).starts_with("sqlite:"))
}

/// The file of a SQLite provider in the configuration directory of an install that has no
/// bootstrap file.
#[cfg(feature = "sqlite")]
const FRESH_DATABASE: &str = "ai6.db";

/// Where the provider is for an install with no bootstrap file: the configuration directory when it
/// holds files of its own (a person keeps those by hand, and a directory takes no change), else a
/// SQLite database in it, which a first start can write its seeded records to.
#[cfg(feature = "sqlite")]
fn fresh_location(dir: &Path) -> String {
    let empty =
        std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none()) || !dir.exists();
    if empty || dir.join(FRESH_DATABASE).is_file() {
        format!("sqlite:{}", dir.join(FRESH_DATABASE).display())
    } else {
        dir.display().to_string()
    }
}

#[cfg(not(feature = "sqlite"))]
fn fresh_location(dir: &Path) -> String {
    dir.display().to_string()
}

fn registry_location(
    registry: &RegistrySettings,
    provider: String,
    made_for_the_file: bool,
    state_dir: impl FnOnce() -> Result<PathBuf, BootstrapError>,
) -> Result<String, BootstrapError> {
    if let Some(location) = &registry.location {
        return Ok(location.clone());
    }
    if is_sql_location(&provider) {
        // An install that had a file Registry before the provider became a database keeps it.
        if made_for_the_file && let Ok(kept) = state_dir().map(|dir| dir.join("registry")) {
            let none = std::fs::symlink_metadata(&kept)
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
            if !none {
                return Ok(kept.display().to_string());
            }
        }
        return Ok(provider);
    }
    Ok(state_dir()?.join("registry").display().to_string())
}

fn registry_password<'a>(
    registry: &'a RegistrySettings,
    provider: &'a ProviderSettings,
) -> Option<&'a SecretRef> {
    match (&registry.password, &registry.location) {
        (Some(password), _) => Some(password),
        (None, None) => provider.password.as_ref(),
        (None, Some(_)) => None,
    }
}

/// A value read from a bootstrap file, with where it came from.
#[derive(Debug, Clone, Default)]
pub struct Located<T> {
    /// The value; its relative paths are already resolved against the file's directory.
    pub value: T,
    /// The file it was read from; `None` when no file was found and every key is a default.
    pub path: Option<PathBuf>,
    /// The tables and fields of the file left out because this release does not declare them
    /// (only a degraded read, [`Bootstrap::find_degraded`], leaves any out).
    pub refused: Vec<RefusedField>,
}

/// A table or field of a bootstrap file that a degraded read left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedField {
    /// The file it is in.
    pub file: PathBuf,
    /// Its dotted path in the file.
    pub field: String,
    /// Why it was left out: a rename names the new place.
    pub reason: String,
}

impl fmt::Display for RefusedField {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: `{}` {}",
            self.file.display(),
            self.field,
            self.reason
        )
    }
}

impl<T> Located<T> {
    /// The directory of the file it was read from.
    pub fn dir(&self) -> Option<&Path> {
        self.path.as_deref().and_then(Path::parent)
    }
}

/// Where a bootstrap file is looked for, in order; the first that exists is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPath {
    /// A path given on the command line; it must exist.
    pub explicit: Option<PathBuf>,
    /// The path the environment variable names; it must exist.
    pub variable: Option<(String, PathBuf)>,
    /// The places looked in otherwise, in order; a missing one is skipped.
    pub candidates: Vec<PathBuf>,
}

impl SearchPath {
    /// The search for `name` (such as [`FILE_NAME`]): `explicit`, then the path environment
    /// variable `variable` names, then `name` in the user's configuration directory
    /// ([`platform_config_dir`]), then in the system's ([`system_config_dir`]).
    pub fn new(name: &str, variable: &str, explicit: Option<&Path>) -> Self {
        let named = std::env::var_os(variable)
            .filter(|value| !value.is_empty())
            .map(|value| (variable.to_owned(), PathBuf::from(value)));
        let candidates = [platform_config_dir().ok(), system_config_dir()]
            .into_iter()
            .flatten()
            .map(|dir| dir.join(name))
            .collect();
        Self {
            explicit: explicit.map(Path::to_path_buf),
            variable: named,
            candidates,
        }
    }

    /// The file to read, or `None` when there is none and the defaults apply.
    ///
    /// # Errors
    ///
    /// `NotFound` when the command line or the environment names a file that does not
    /// exist.
    pub fn locate(&self) -> Result<Option<PathBuf>, BootstrapError> {
        let must_exist = |path: &Path, what: &str| {
            if path.is_file() {
                Ok(Some(path.to_path_buf()))
            } else {
                Err(BootstrapError::new(
                    io::ErrorKind::NotFound,
                    format!("{}, named by {what}, does not exist", path.display()),
                ))
            }
        };
        if let Some(path) = &self.explicit {
            return must_exist(path, "--config");
        }
        if let Some((variable, path)) = &self.variable {
            return must_exist(path, variable);
        }
        Ok(self.candidates.iter().find(|path| path.is_file()).cloned())
    }
}

/// The `[provider]` keys that are the `registry` record's `provider` table now.
const MOVED_PROVIDER_KEYS: [&str; 4] = [
    "loadout_bytes",
    "loadout_value_chars",
    "access_policy_bytes",
    "replace_retry",
];

/// Refuses a file that still holds the limits the `registry` record replaces, naming the record.
/// A file that cannot be read or parsed passes: [`read_file`] reports that.
fn refuse_moved_limits(path: &Path) -> Result<(), BootstrapError> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(());
    };
    let Ok(document) = format::parse(path, &text) else {
        return Ok(());
    };
    let mut moved = Vec::new();
    if member(&document, "registry").is_some_and(|registry| member(registry, "limits").is_some()) {
        moved.push("[registry.limits] is the `limits` of the `registry` record".to_owned());
    }
    if let Some(provider) = member(&document, "provider") {
        for key in MOVED_PROVIDER_KEYS {
            if member(provider, key).is_some() {
                moved.push(format!(
                    "[provider] {key} is `{key}` in the `provider` table of the `registry` record"
                ));
            }
        }
    }
    if moved.is_empty() {
        return Ok(());
    }
    Err(BootstrapError::invalid(
        path,
        format!(
            "{}; the Registry's and the configuration provider's limits are a record in the \
             configuration provider, applied while the program runs: remove them from this file \
             and set the `registry` record (`ai6ctl apply`, or Outer Office's Registry limits)",
            moved.join("; ")
        ),
    ))
}

/// The dotted path of the field `message` says is not declared, found in `document`.
/// The message names the field, and the whole path to it below the top.
/// The member `key` of `node`, when `node` is a table that has one.
fn member<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    <&Map>::try_from(node).ok()?.get(key)
}

fn undeclared_path(message: &str, document: &Value) -> Option<Vec<String>> {
    let marker = "' is not a declared field";
    let end = message.find(marker)?;
    let name = message[..end].rsplit('\'').next()?;
    // Below the top the message names the whole path, joined by dots.
    let named: Vec<String> = name.split('.').map(str::to_owned).collect();
    if named.len() > 1
        && named
            .iter()
            .try_fold(document, |node, key| member(node, key))
            .is_some()
    {
        return Some(named);
    }
    let mut paths = Vec::new();
    collect_paths(document, &mut Vec::new(), name, &mut paths);
    // A bare name is the top-level one, the shortest path that has it.
    paths.into_iter().min_by_key(Vec::len)
}

fn collect_paths(node: &Value, at: &mut Vec<String>, name: &str, found: &mut Vec<Vec<String>>) {
    let Ok(table) = <&Map>::try_from(node) else {
        return;
    };
    for entry in table {
        let key = entry.key();
        at.push(key.to_owned());
        if key == name {
            found.push(at.clone());
        }
        collect_paths(entry.value(), at, name, found);
        at.pop();
    }
}

fn remove_path(document: &mut Value, path: &[String]) -> bool {
    let Some((last, parents)) = path.split_last() else {
        return false;
    };
    let mut node = document;
    for key in parents {
        let Some(child) = TryAsMut::<Map>::try_as_mut(node).and_then(|table| table.get_mut(key))
        else {
            return false;
        };
        node = child;
    }
    TryAsMut::<Map>::try_as_mut(node).is_some_and(|table| table.discard(last))
}

/// What `path` holds with every table or field this release does not declare taken out, and each
/// one named, when taking them out is all `first` needs; `None` for any other fault.
fn without_undeclared(
    path: &Path,
    first: &BootstrapError,
) -> Option<(Bootstrap, Vec<RefusedField>)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut document = format::parse(path, &text).ok()?;
    let mut refused = Vec::new();
    let mut message = first.to_string();
    loop {
        let field = undeclared_path(&message, &document)?;
        if !remove_path(&mut document, &field) {
            return None;
        }
        let reason = match crate::directorates::m::config::RENAMED_TABLES
            .iter()
            .find(|(old, _)| field.len() == 1 && *old == field[0])
        {
            Some((old, new)) => format!("is not read here: `[{old}]` is now `[{new}]`"),
            None => "is not a declared field of this release and is ignored".to_owned(),
        };
        refused.push(RefusedField {
            file: path.to_owned(),
            field: field.join("."),
            reason,
        });
        match format::read_parsed::<Bootstrap>(&document) {
            Ok(value) => return Bootstrap::resolved(path, value).ok().map(|v| (v, refused)),
            Err(error) => message = error.to_string(),
        }
    }
}

/// Reads a bootstrap document of type `T` from `path`, in the format its extension names.
///
/// # Errors
///
/// `NotFound` or another I/O kind when the file cannot be read, `InvalidData` when it is not
/// valid in its format or has a key `T` does not know (the error names the key).
pub fn read_file<T: FromValue>(path: &Path) -> Result<T, BootstrapError> {
    Format::for_path(path)
        .map_err(|error| BootstrapError::new(io::ErrorKind::InvalidInput, error.to_string()))?;
    let text = std::fs::read_to_string(path).map_err(|error| {
        BootstrapError::new(error.kind(), format!("{}: {error}", path.display()))
    })?;
    format::read(path, &text).map_err(|error| BootstrapError::invalid(path, error))
}

/// Reads a PEM file of certificate authorities (`[unex] ca_file`, `ai6ctl --ca-file`): the DER of
/// each certificate in it, in file order. Anything else in the file is ignored.
///
/// # Errors
///
/// The I/O error's kind when the file cannot be read; `InvalidData` when its PEM is broken, it
/// holds no certificate, or a certificate cannot be parsed. Each message names `path`.
pub fn read_ca_file(path: &Path) -> Result<Vec<Vec<u8>>, BootstrapError> {
    let pem = std::fs::read(path).map_err(|error| {
        BootstrapError::new(error.kind(), format!("{}: {error}", path.display()))
    })?;
    let mut certificates = Vec::new();
    for certificate in CertificateDer::pem_slice_iter(&pem) {
        let certificate = certificate
            .map_err(|error| BootstrapError::invalid(path, format!("broken PEM: {error}")))?;
        // A TLS library would skip a certificate it cannot use as a root, which only shows
        // later as a refused connection.
        webpki::anchor_from_trusted_cert(&certificate).map_err(|error| {
            BootstrapError::invalid(path, format!("a certificate cannot be read: {error}"))
        })?;
        certificates.push(certificate.to_vec());
    }
    if certificates.is_empty() {
        return Err(BootstrapError::invalid(path, "holds no certificate"));
    }
    Ok(certificates)
}

/// A path from a file, resolved against the file's directory when relative.
fn beside(dir: &Path, path: &Path) -> PathBuf {
    if path.is_relative() {
        dir.join(path)
    } else {
        path.to_path_buf()
    }
}

/// A provider or Registry location from a file: a relative directory or `sqlite:` path is
/// resolved against the file's directory; a URL is left as it is.
fn location_beside(dir: &Path, location: &str) -> String {
    if location.starts_with("postgres://") || location.starts_with("postgresql://") {
        return location.to_owned();
    }
    for prefix in ["sqlite://", "sqlite:"] {
        if let Some(path) = location.strip_prefix(prefix) {
            let (path, query) = path
                .split_once('?')
                .map_or((path, None), |(p, q)| (p, Some(q)));
            let resolved = beside(dir, Path::new(path));
            let mut resolved = format!("sqlite:{}", resolved.display());
            if let Some(query) = query {
                resolved.push('?');
                resolved.push_str(query);
            }
            return resolved;
        }
    }
    beside(dir, Path::new(location)).display().to_string()
}

/// Whether `location` names a SQL database rather than a directory.
pub fn is_sql_location(location: &str) -> bool {
    location.starts_with("sqlite:")
        || location.starts_with("postgres://")
        || location.starts_with("postgresql://")
}

impl ProviderSettings {
    fn resolve(&mut self, dir: &Path) {
        if let Some(location) = &self.location {
            self.location = Some(location_beside(dir, location));
        }
        self.password = self.password.take().map(|secret| secret.relative_to(dir));
    }

    /// The poll interval: [`DEFAULT_POLL`] unless the file says otherwise.
    pub fn poll(&self) -> Duration {
        self.poll.map_or(DEFAULT_POLL, |seconds| seconds.0)
    }

    /// How start keeps trying to open the provider and the Registry.
    ///
    /// # Errors
    /// When `retry_factor` is not a finite number, or is negative.
    pub fn start_retry(&self) -> Result<StartRetry, String> {
        StartRetry::new(
            self.retry_first.map_or(StartRetry::DEFAULT_FIRST, |s| s.0),
            self.retry_factor.unwrap_or(StartRetry::DEFAULT_FACTOR),
            self.retry_longest
                .map_or(StartRetry::DEFAULT_LONGEST, |s| s.0),
            self.retry_for.map(|s| s.0),
        )
    }
}

impl RegistrySettings {
    fn resolve(&mut self, dir: &Path) {
        if let Some(location) = &self.location {
            self.location = Some(location_beside(dir, location));
        }
        self.password = self.password.take().map(|secret| secret.relative_to(dir));
    }

    /// The Headquarters lease: [`DEFAULT_LEASE`](crate::DEFAULT_LEASE) unless the file says
    /// otherwise.
    pub fn headquarters_lease(&self) -> Duration {
        self.headquarters_lease.map_or(
            crate::directorates::registry::store::DEFAULT_LEASE,
            |seconds| seconds.0,
        )
    }

    /// How long a SQLite connection waits for another's lock: 30 s unless the file says
    /// otherwise.
    pub fn sqlite_busy_timeout(&self) -> Duration {
        self.sqlite_busy_timeout
            .map_or(DEFAULT_SQLITE_BUSY_TIMEOUT, |seconds| seconds.0)
    }

    /// Connections a database keeps: 2 (the Registry's and the roster's) unless the file says
    /// otherwise.
    pub fn pool_size(&self) -> usize {
        self.pool_size
            .map_or(DEFAULT_POOL_SIZE, |size| size as usize)
    }

    /// How long a PostgreSQL statement may run: a quarter of the Headquarters lease unless the
    /// file says otherwise.
    pub fn statement_timeout(&self) -> Duration {
        self.statement_timeout
            .map_or(self.headquarters_lease() / 4, |seconds| seconds.0)
    }

    /// How long a PostgreSQL statement waits for a lock: a quarter of the Headquarters lease
    /// unless the file says otherwise.
    pub fn lock_timeout(&self) -> Duration {
        self.lock_timeout
            .map_or(self.headquarters_lease() / 4, |seconds| seconds.0)
    }

    /// How long PostgreSQL leaves a transaction open and idle: a quarter of the Headquarters
    /// lease unless the file says otherwise.
    pub fn idle_in_transaction_timeout(&self) -> Duration {
        self.idle_in_transaction_timeout
            .map_or(self.headquarters_lease() / 4, |seconds| seconds.0)
    }

    /// How long a call waits for a free connection; `None` waits as long as it takes.
    pub fn checkout_timeout(&self) -> Option<Duration> {
        self.checkout_timeout
            .map(|seconds| seconds.0)
            .filter(|wait| !wait.is_zero())
    }
}

/// How long a SQLite connection waits for another's lock when the file says nothing: a slow
/// disk or a busy CI runner must not turn into a refused write.
pub(crate) const DEFAULT_SQLITE_BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// Connections a database keeps when the file says nothing: the Registry's and the roster's, which
/// share it, one each as they were when each opened a database of its own.
pub const DEFAULT_POOL_SIZE: usize = 2;

impl PluginSettings {
    /// The directory, beside the program's own, that a package puts its provider libraries in.
    pub const LIBRARY_DIR: &str = "lib/ai6";

    /// What a program scans for provider libraries: `paths` when it names any, else the
    /// directories [`PluginSettings::default_paths`] finds for the running program.
    pub fn scan_paths(&self) -> Vec<PathBuf> {
        if self.paths.is_empty() {
            Self::default_paths(std::env::current_exe().ok().as_deref())
        } else {
            self.paths.clone()
        }
    }

    /// The directories scanned when no path is set: the one holding `executable`, and
    /// `../lib/ai6` beside it, each only where it is a directory.
    pub fn default_paths(executable: Option<&Path>) -> Vec<PathBuf> {
        let Some(directory) = executable.and_then(Path::parent) else {
            return Vec::new();
        };
        let packaged = directory
            .parent()
            .map(|parent| parent.join(Self::LIBRARY_DIR));
        std::iter::once(directory.to_path_buf())
            .chain(packaged)
            .filter(|path| path.is_dir())
            .collect()
    }

    fn resolve(&mut self, dir: &Path) {
        for path in &mut self.paths {
            *path = beside(dir, path);
        }
    }
}

impl Bootstrap {
    /// Finds the bootstrap file ([`SearchPath`] for [`FILE_NAME`] and [`CONFIG_ENV`]) and
    /// reads it; with none, every key at its default.
    ///
    /// # Errors
    ///
    /// As [`SearchPath::locate`] and [`Bootstrap::read`].
    pub fn find(explicit: Option<&Path>) -> Result<Located<Self>, BootstrapError> {
        Self::find_in(&SearchPath::new(FILE_NAME, CONFIG_ENV, explicit))
    }

    /// As [`Bootstrap::find`], along a given search path.
    ///
    /// # Errors
    ///
    /// As [`Bootstrap::find`].
    pub fn find_in(search: &SearchPath) -> Result<Located<Self>, BootstrapError> {
        match search.locate()? {
            Some(path) => Ok(Located {
                value: Self::read(&path)?,
                path: Some(path),
                refused: Vec::new(),
            }),
            None => Ok(Located::default()),
        }
    }

    /// Reads the bootstrap file at `path`, resolving its relative paths against its
    /// directory.
    ///
    /// # Errors
    ///
    /// As [`read_file`]; and `InvalidData` when `[unex] url` is empty.
    pub fn read(path: &Path) -> Result<Self, BootstrapError> {
        refuse_moved_limits(path)?;
        Self::resolved(path, read_file(path)?)
    }

    /// As [`Bootstrap::find`], but a table or field the file has and this release does not
    /// declare is left out and named in [`Located::refused`], so the program starts degraded
    /// instead of refusing to start. Any other fault is as [`Bootstrap::find`] reports it.
    ///
    /// # Errors
    ///
    /// As [`Bootstrap::find`], for everything but an undeclared field.
    pub fn find_degraded(explicit: Option<&Path>) -> Result<Located<Self>, BootstrapError> {
        Self::find_degraded_in(&SearchPath::new(FILE_NAME, CONFIG_ENV, explicit))
    }

    /// As [`Bootstrap::find_degraded`], along a given search path.
    ///
    /// # Errors
    ///
    /// As [`Bootstrap::find_degraded`].
    pub fn find_degraded_in(search: &SearchPath) -> Result<Located<Self>, BootstrapError> {
        let Some(path) = search.locate()? else {
            return Ok(Located::default());
        };
        match Self::read(&path) {
            Ok(value) => Ok(Located {
                value,
                path: Some(path),
                refused: Vec::new(),
            }),
            Err(first) => match without_undeclared(&path, &first) {
                Some((value, refused)) => Ok(Located {
                    value,
                    path: Some(path),
                    refused,
                }),
                None => Err(first),
            },
        }
    }

    fn resolved(path: &Path, mut value: Self) -> Result<Self, BootstrapError> {
        let dir = path.parent().unwrap_or(Path::new("."));
        value.provider.resolve(dir);
        value.registry.resolve(dir);
        let station = &mut value.station;
        station.state_dir = station.state_dir.take().map(|state| beside(dir, &state));
        station.identity.dir = station.identity.dir.take().map(|id| beside(dir, &id));
        station.secrets.dir = station.secrets.dir.take().map(|kept| beside(dir, &kept));
        station.plugins.resolve(dir);
        let unex = &mut value.unex;
        if unex.url.as_deref().is_some_and(|url| url.trim().is_empty()) {
            return Err(BootstrapError::invalid(path, "[unex] url is empty"));
        }
        unex.ca_file = unex.ca_file.take().map(|file| beside(dir, &file));
        unex.station_token = unex
            .station_token
            .take()
            .map(|token| token.relative_to(dir));
        unex.proxy_secret = unex
            .proxy_secret
            .take()
            .map(|secret| secret.relative_to(dir));
        unex.factor_key = unex.factor_key.take().map(|key| key.relative_to(dir));
        unex.state_dir = unex.state_dir.take().map(|state| beside(dir, &state));
        unex.relay_key = unex.relay_key.take().map(|key| beside(dir, &key));
        unex.agent_link_identity = unex
            .agent_link_identity
            .take()
            .map(|identity| identity.relative_to(dir));
        unex.browser_link_identity = unex
            .browser_link_identity
            .take()
            .map(|identity| identity.relative_to(dir));
        unex.pages_key = unex.pages_key.take().map(|key| key.relative_to(dir));
        unex.liaison.identity = unex
            .liaison
            .identity
            .take()
            .map(|identity| identity.relative_to(dir));
        unex.pages.dir = unex.pages.dir.take().map(|pages| beside(dir, &pages));
        unex.plugins.resolve(dir);
        value.policies_file = value.policies_file.take().map(|file| beside(dir, &file));
        for (what, secret) in [
            ("[provider] password", &value.provider.password),
            ("[registry] password", &value.registry.password),
            ("[unex] station_token", &value.unex.station_token),
            ("[unex] proxy_secret", &value.unex.proxy_secret),
            ("[unex] factor_key", &value.unex.factor_key),
            (
                "[unex] agent_link_identity",
                &value.unex.agent_link_identity,
            ),
            (
                "[unex] browser_link_identity",
                &value.unex.browser_link_identity,
            ),
            ("[unex] pages_key", &value.unex.pages_key),
            ("[unex.liaison] identity", &value.unex.liaison.identity),
        ] {
            if let Some(SecretRef::Named(_)) = secret {
                return Err(BootstrapError::invalid(
                    path,
                    format!(
                        "{what} names a [secret.<name>], which is read only from the \
                         configuration provider; name its provider here"
                    ),
                ));
            }
        }
        Ok(value)
    }
}

impl Located<Bootstrap> {
    /// The Station's state directory: `[station] state_dir`, else [`platform_state_dir`].
    ///
    /// # Errors
    ///
    /// `NotFound` when neither is set and the platform's cannot be determined.
    pub fn state_dir(&self) -> Result<PathBuf, BootstrapError> {
        match &self.value.station.state_dir {
            Some(dir) => Ok(dir.clone()),
            None => platform_state_dir(),
        }
    }

    /// The configuration provider's location: `[provider] location`, else `ai6.db` beside the
    /// bootstrap file or the directory holding it, when it holds records or what may be one
    /// ([`provider_note`](Self::provider_note) says which), else the same in [`platform_config_dir`].
    ///
    /// # Errors
    ///
    /// `NotFound` when none can be determined.
    pub fn provider_location(&self) -> Result<String, BootstrapError> {
        provider_location(&self.value.provider, self.dir(), &self.refused)
    }

    /// The Registry's location: `[registry] location`, else the provider's database when the
    /// provider is SQL, else `registry` in the state directory.
    ///
    /// # Errors
    ///
    /// As [`state_dir`](Self::state_dir) and [`provider_location`](Self::provider_location).
    pub fn registry_location(&self) -> Result<String, BootstrapError> {
        registry_location(
            &self.value.registry,
            self.provider_location()?,
            made_for_the_file(&self.value.provider, self.dir(), &self.refused),
            || self.state_dir(),
        )
    }

    /// What a start tells the person of where the configuration is, when no
    /// `[provider] location` names it and something beside the bootstrap file may be meant for it.
    pub fn provider_note(&self) -> Option<String> {
        match (&self.value.provider.location, self.dir()) {
            (None, Some(dir)) => file_location_note(dir, &self.value.provider, &self.refused),
            _ => None,
        }
    }

    /// The Registry's password: `[registry] password`, else the provider's when the Registry
    /// is the provider's database.
    pub fn registry_password(&self) -> Option<&SecretRef> {
        registry_password(&self.value.registry, &self.value.provider)
    }

    /// The identity directory: `[station.identity] dir`, else the state directory.
    ///
    /// # Errors
    ///
    /// As [`state_dir`](Self::state_dir).
    pub fn identity_dir(&self) -> Result<PathBuf, BootstrapError> {
        match &self.value.station.identity.dir {
            Some(dir) => Ok(dir.clone()),
            None => self.state_dir(),
        }
    }

    /// The secrets directory: `[station.secrets] dir`, else `secrets` beside the bootstrap file,
    /// else in [`platform_config_dir`].
    ///
    /// # Errors
    ///
    /// `NotFound` when none can be determined.
    pub fn secrets_dir(&self) -> Result<PathBuf, BootstrapError> {
        if let Some(dir) = &self.value.station.secrets.dir {
            return Ok(dir.clone());
        }
        match self.dir() {
            Some(dir) => Ok(dir.join("secrets")),
            None => platform_config_dir().map(|dir| dir.join("secrets")),
        }
    }

    /// The Station's listener: `[station] listen`, else [`DEFAULT_LISTEN`].
    pub fn listen(&self) -> SocketAddr {
        self.value.station.listen.unwrap_or(DEFAULT_LISTEN)
    }
}

fn environment(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

fn home() -> Option<PathBuf> {
    environment("HOME")
        .or_else(|| environment("USERPROFILE"))
        .map(PathBuf::from)
}

/// The user's AI6 configuration directory: `XDG_CONFIG_HOME/ai6`, `%APPDATA%\ai6` on
/// Windows, else `~/.config/ai6`.
///
/// # Errors
///
/// `NotFound` when no home directory can be determined.
pub fn platform_config_dir() -> Result<PathBuf, BootstrapError> {
    if let Some(path) = environment("XDG_CONFIG_HOME") {
        return Ok(PathBuf::from(path).join("ai6"));
    }
    #[cfg(windows)]
    if let Some(path) = environment("APPDATA") {
        return Ok(PathBuf::from(path).join("ai6"));
    }
    home()
        .map(|home| home.join(".config").join("ai6"))
        .ok_or_else(|| {
            BootstrapError::new(
                io::ErrorKind::NotFound,
                "could not determine the user's configuration directory",
            )
        })
}

/// The system's AI6 configuration directory: `/etc/ai6` on Unix, `%ProgramData%\ai6` on
/// Windows; `None` where there is none.
pub fn system_config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    return environment("ProgramData").map(|path| PathBuf::from(path).join("ai6"));
    #[cfg(not(windows))]
    Some(PathBuf::from("/etc/ai6"))
}

/// The platform's AI6 state directory: `%LOCALAPPDATA%\AI6` on Windows, else
/// `XDG_STATE_HOME/AI6` or `~/.local/state/AI6`.
///
/// # Errors
///
/// `NotFound` when no home directory can be determined.
pub fn platform_state_dir() -> Result<PathBuf, BootstrapError> {
    #[cfg(windows)]
    if let Some(path) = environment("LOCALAPPDATA") {
        return Ok(PathBuf::from(path).join("AI6"));
    }
    environment("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".local").join("state")))
        .map(|base| base.join("AI6"))
        .ok_or_else(|| {
            BootstrapError::new(
                io::ErrorKind::NotFound,
                "could not determine AI6's state directory",
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::m::assistant::AssistantSettings;
    use crate::directorates::m::config::{StationRuntime, UnexRecord};
    use crate::directorates::m::roster::RosterSettings;

    fn from_toml<T: FromValue>(text: &str) -> Result<T, String> {
        format::read(Path::new("a.toml"), text).map_err(|error| error.to_string())
    }

    /// The secrets a change of `T` from `stored` to `sent` would send elsewhere, each with the setting that says so.
    fn sent_elsewhere<T: guatiao::Schema>(
        stored: serde_json::Value,
        sent: serde_json::Value,
    ) -> Vec<(String, Option<String>)> {
        let value = |json: serde_json::Value| guatiao_serde::from_serde(json).unwrap();
        let schema = guatiao::schema::inline_refs(&T::schema().unwrap()).unwrap();
        guatiao::schema::destinations_changed(
            guatiao::schema::read::SchemaRef::new(&schema).unwrap(),
            &value(sent),
            &value(stored),
            "<redacted>",
        )
        .unwrap()
        .into_iter()
        .map(|bound| (bound.key, bound.by))
        .collect()
    }

    #[test]
    fn a_changed_address_of_a_database_or_the_gateway_is_one_for_the_secret_beside_it() {
        use serde_json::json;
        let by = |key: &str, by: &str| vec![(key.to_owned(), Some(by.to_owned()))];
        let held = json!({"secret": "db"});
        for location in [
            "postgres://ai6@other/ai6",
            "postgres://ai6@db/ai6?sslmode=disable",
        ] {
            let stored = json!({"location": "postgres://ai6@db/ai6", "password": held});
            let sent = json!({"location": location, "password": held});
            assert_eq!(
                sent_elsewhere::<ProviderSettings>(stored.clone(), sent.clone()),
                by("password", "location"),
                "{location}"
            );
            assert_eq!(
                sent_elsewhere::<RegistrySettings>(stored, sent),
                by("password", "location"),
                "{location}"
            );
        }
        let stored = json!({"url": "https://hq.example/a", "station_token": held});
        let changed = |sent| sent_elsewhere::<UnexSettings>(stored.clone(), sent);
        assert!(changed(json!({"url": "https://hq.example/b", "station_token": held})).is_empty());
        assert_eq!(
            changed(json!({"url": "https://hq.example:8443/a", "station_token": held})),
            by("station_token", "url")
        );
        assert_eq!(
            changed(
                json!({"url": "https://hq.example/a", "ca_file": "/tmp/ca.pem", "station_token": held})
            ),
            by("station_token", "ca_file")
        );
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn an_install_with_no_bootstrap_file_keeps_its_records_in_a_database_unless_a_directory_has_files()
     {
        let root = tempfile::tempdir().unwrap();
        let fresh = root.path().join("fresh");
        assert_eq!(
            fresh_location(&fresh),
            format!("sqlite:{}", fresh.join(FRESH_DATABASE).display()),
            "a directory that is not there yet"
        );
        std::fs::create_dir_all(&fresh).unwrap();
        assert!(
            fresh_location(&fresh).starts_with("sqlite:"),
            "an empty one"
        );
        std::fs::write(fresh.join(FRESH_DATABASE), b"").unwrap();
        std::fs::write(fresh.join("agents.toml"), "[agent.007]\n").unwrap();
        assert!(
            fresh_location(&fresh).starts_with("sqlite:"),
            "once the database is there it is the provider"
        );
        let kept = root.path().join("kept");
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(kept.join("agents.toml"), "[agent.007]\n").unwrap();
        assert_eq!(fresh_location(&kept), kept.display().to_string());
    }

    #[cfg(feature = "sqlite")]
    fn located_file(dir: &Path, text: &str) -> Located<Bootstrap> {
        let file = dir.join(FILE_NAME);
        std::fs::write(&file, text).unwrap();
        Bootstrap::find_in(&SearchPath {
            explicit: Some(file),
            variable: None,
            candidates: Vec::new(),
        })
        .unwrap()
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn a_file_that_sets_only_the_listener_leaves_the_fresh_install_s_database() {
        let root = tempfile::tempdir().unwrap();
        let located = located_file(root.path(), "[unex]\nlisten = '127.0.0.1:0'\n");
        let want = format!("sqlite:{}", root.path().join(FRESH_DATABASE).display());
        assert_eq!(located.provider_location().unwrap(), want);
        assert_eq!(located.registry_location().unwrap(), want);
        assert_eq!(located.unex_registry_location().unwrap(), want);
        // The gateway's listener is the Station's origin: both read the one setting.
        assert_eq!(located.unex_listen(), "127.0.0.1:0".parse().unwrap());
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn a_directory_with_records_in_it_stays_the_provider_with_a_file_beside_them() {
        for (what, name) in [
            ("a family file", "agents.toml"),
            ("a family file in yaml", "operations.yaml"),
            ("a Station's own records", "stations/one/theaters.json"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let record = root.path().join(name);
            std::fs::create_dir_all(record.parent().unwrap()).unwrap();
            std::fs::write(&record, "").unwrap();
            let located = located_file(root.path(), "[unex]\nlisten = '127.0.0.1:0'\n");
            assert_eq!(
                located.provider_location().unwrap(),
                root.path().display().to_string(),
                "{what}"
            );
        }
        // The machine's system limits file and other files are not records.
        let root = tempfile::tempdir().unwrap();
        for name in [
            "policies.cfg",
            "notes.txt",
            ".operations.toml.swp",
            "access.log",
        ] {
            std::fs::write(root.path().join(name), "").unwrap();
        }
        std::fs::create_dir_all(root.path().join("state/registry")).unwrap();
        let located = located_file(root.path(), "[unex]\nlisten = '127.0.0.1:0'\n");
        assert!(located.provider_location().unwrap().starts_with("sqlite:"));
        assert_eq!(located.provider_note(), None);
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn what_may_be_a_persons_records_keeps_the_directory_and_is_named() {
        let listener = "[unex]\nlisten = '127.0.0.1:0'\n";
        for name in [
            "agents.toml.bak",
            "agents.conf",
            "Operations.TOML.old",
            "WATCHES.yml.off",
            "conf.d/agents.toml",
            "mine/Loadouts.Json",
            "stations",
        ] {
            let root = tempfile::tempdir().unwrap();
            let made = root.path().join(name);
            if name == "stations" {
                std::fs::create_dir(&made).unwrap();
            } else {
                std::fs::create_dir_all(made.parent().unwrap()).unwrap();
                std::fs::write(&made, "[agent.a]\nhandler = 'claude'\n").unwrap();
            }
            let located = located_file(root.path(), listener);
            let kept = root.path().display().to_string();
            assert_eq!(located.provider_location().unwrap(), kept, "{name}");
            let note = located.provider_note().expect(name);
            let first = name.split('/').next().unwrap();
            assert!(note.contains(first), "{name}: {note}");
            assert!(note.contains("[provider] location"), "{note}");

            // Once an earlier start has made the database, it stays in use, and says so.
            std::fs::write(root.path().join(FRESH_DATABASE), "").unwrap();
            let location = located.provider_location().unwrap();
            assert!(location.starts_with("sqlite:"), "{name}: {location}");
            assert!(located.provider_note().unwrap().contains("is not read"));
        }
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn family_files_stay_the_provider_beside_a_database_that_is_then_named_as_unread() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(FRESH_DATABASE), "").unwrap();
        let located = located_file(root.path(), "[unex]\nlisten = '127.0.0.1:0'\n");
        assert!(located.provider_location().unwrap().starts_with("sqlite:"));
        assert_eq!(located.provider_note(), None);
        std::fs::write(root.path().join("agents.toml"), "").unwrap();
        let kept = root.path().display().to_string();
        assert_eq!(located.provider_location().unwrap(), kept);
        let note = located.provider_note().unwrap();
        assert!(note.contains(FRESH_DATABASE), "{note}");
    }

    /// A link into a share that is not mounted, and a folder that cannot be read now.
    #[cfg(all(unix, feature = "sqlite"))]
    #[test]
    fn records_that_cannot_be_reached_now_keep_the_directory() {
        use std::os::unix::fs::PermissionsExt as _;
        let listener = "[unex]\nlisten = '127.0.0.1:0'\n";
        let root = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/nowhere/ai6/agents.toml", root.path().join("agents.toml"))
            .unwrap();
        let located = located_file(root.path(), listener);
        let kept = root.path().display().to_string();
        assert_eq!(located.provider_location().unwrap(), kept);
        assert!(located.provider_note().unwrap().contains("agents.toml"));

        let root = tempfile::tempdir().unwrap();
        let stations = root.path().join("stations");
        std::fs::create_dir(&stations).unwrap();
        let closed = std::fs::Permissions::from_mode(0o000);
        std::fs::set_permissions(&stations, closed).unwrap();
        let located = located_file(root.path(), listener);
        let kept = root.path().display().to_string();
        assert_eq!(located.provider_location().unwrap(), kept);
        std::fs::set_permissions(&stations, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// Records in the bootstrap file itself, or a misspelt `[provider]`, which a start leaves out.
    #[cfg(feature = "sqlite")]
    #[test]
    fn a_table_the_bootstrap_file_may_not_have_keeps_the_directory() {
        for table in [
            "[agent.\"007\"]\nhandler = 'claude'\n",
            "[providr]\nlocation = 'postgres://db.example/ai6'\n",
            "[provider]\nlocaton = 'postgres://db.example/ai6'\n",
        ] {
            let root = tempfile::tempdir().unwrap();
            let file = root.path().join(FILE_NAME);
            std::fs::write(&file, table).unwrap();
            let located = Bootstrap::find_degraded_in(&SearchPath {
                explicit: Some(file),
                variable: None,
                candidates: Vec::new(),
            })
            .unwrap();
            assert_eq!(located.refused.len(), 1, "{table}");
            let kept = root.path().display().to_string();
            assert_eq!(located.provider_location().unwrap(), kept, "{table}");
            let note = located.provider_note().unwrap();
            assert!(note.contains(&located.refused[0].field), "{note}");
        }
        // A database's password, and no word of which database.
        let root = tempfile::tempdir().unwrap();
        let located = located_file(
            root.path(),
            "[provider]\npassword = { provider = 'file', key = 'db' }\n",
        );
        let kept = root.path().display().to_string();
        assert_eq!(located.provider_location().unwrap(), kept);
        assert!(located.provider_note().unwrap().contains("password"));
    }

    #[test]
    fn with_no_paths_the_programs_own_directories_are_scanned_and_a_set_path_replaces_them() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join("ai6");
        assert_eq!(
            PluginSettings::default_paths(Some(&program)),
            std::slice::from_ref(&bin),
            "only the directory that exists"
        );
        let library = root.path().join(PluginSettings::LIBRARY_DIR);
        std::fs::create_dir_all(&library).unwrap();
        assert_eq!(
            PluginSettings::default_paths(Some(&program)),
            [
                bin.clone(),
                bin.parent().unwrap().join(PluginSettings::LIBRARY_DIR)
            ]
        );
        assert!(PluginSettings::default_paths(None).is_empty());
        let set = PluginSettings {
            paths: vec![PathBuf::from("elsewhere")],
            ..PluginSettings::default()
        };
        assert_eq!(set.scan_paths(), [PathBuf::from("elsewhere")]);
        let none = PluginSettings::default().scan_paths();
        assert_eq!(
            none,
            PluginSettings::default_paths(std::env::current_exe().ok().as_deref())
        );
    }

    #[test]
    fn a_secret_reference_reads_a_file_variable_or_inline_value_and_hides_it() {
        #[derive(FromValue)]
        struct Holder {
            s: SecretRef,
        }
        let secret = |text: &str| from_toml::<Holder>(text).map(|holder| holder.s);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("token"), "s3cret\r\n").unwrap();
        let file = secret("s = { provider = \"file\", key = \"token\" }")
            .unwrap()
            .relative_to(dir.path());
        assert_eq!(file.read().unwrap().as_str(), "s3cret");
        assert_eq!(
            crate::directorates::m::policies::SecretRefKind::of(Some(&file)),
            crate::directorates::m::policies::SecretRefKind::File
        );
        assert_eq!(
            SecretRef::from_value(&file.to_value().unwrap()).unwrap(),
            file
        );

        let inline = secret("s = { provider = \"inline\", value = \"hunter2\" }").unwrap();
        assert!(!format!("{inline:?}").contains("hunter2"));
        assert_eq!(
            crate::directorates::m::policies::SecretRefKind::of(Some(&inline)),
            crate::directorates::m::policies::SecretRefKind::Inline
        );
        assert_eq!(inline.read().unwrap().as_str(), "hunter2");
        assert!(
            inline.to_value().is_err(),
            "an inline secret is never written out"
        );

        let env =
            secret("s = { provider = \"env\", key = \"AI6_TEST_NO_SUCH_VARIABLE\" }").unwrap();
        assert_eq!(
            crate::directorates::m::policies::SecretRefKind::of(Some(&env)),
            crate::directorates::m::policies::SecretRefKind::Env
        );
        assert_eq!(env.read().unwrap_err().kind(), io::ErrorKind::NotFound);

        let named = secret("s = { secret = \"db\" }").unwrap();
        assert_eq!(named, SecretRef::Named("db".to_owned()));
        assert_eq!(named.read().unwrap_err().kind(), io::ErrorKind::Unsupported);
        let elsewhere =
            secret("s = { provider = \"vault\", key = \"db\", mount = \"m\" }").unwrap();
        assert_eq!(
            elsewhere.read().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );

        for refused in [
            "s = { provider = \"file\", key = \"hunter2\", env = \"B\" }",
            "s = { provider = \"file\", key = \"x\", value = \"hunter2\" }",
            "s = { provider = \"env\", key = \"1hunter2\" }",
            "s = { provider = \"inline\", value = \"\" }",
            "s = { provider = \"inline\", value = \"hunter2\", other = 1 }",
            "s = { secret = \"hunter2\", key = \"k\" }",
            "s = { key = \"hunter2\" }",
            "s = { file = \"hunter2\" }",
            "s = \"hunter2\"",
            "s = {}",
            "s = 12345",
        ] {
            let refusal = secret(refused).map(|_| ()).unwrap_err();
            assert!(refusal.contains("'s'"), "{refused}: {refusal}");
            assert!(!refusal.contains("hunter2"), "{refused}: {refusal}");
        }
    }

    fn located(text: &str) -> Located<Bootstrap> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, text).unwrap();
        Bootstrap::find(Some(&path)).unwrap()
    }

    #[test]
    fn browser_webtransport_is_an_explicit_reported_opt_in() {
        let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
        let default = located("[unex]");
        assert!(!default.value.unex.webtransport);
        assert!(
            policy
                .judge_unex_bootstrap(&crate::directorates::m::policies::UnexBootstrapKeys::of(
                    &default
                ))
                .unwrap()
                .is_empty()
        );
        let enabled = located("[unex]\nwebtransport = true");
        assert!(enabled.value.unex.webtransport);
        assert!(
            policy
                .judge_unex_bootstrap(&crate::directorates::m::policies::UnexBootstrapKeys::of(
                    &enabled
                ))
                .unwrap()
                .iter()
                .any(|f| f.key == "unex.webtransport")
        );
    }

    #[test]
    fn no_report_clearance_or_marking_list_is_a_registry_limit() {
        // Who is cleared for what, and the marking lists, are the Registry's and the roster's.
        let reports = serde_json::to_value(guatiao_serde::Serializable::from(
            &crate::settings::schema("record.registry.limits.reports").unwrap(),
        ))
        .unwrap();
        let keys = reports["properties"].as_object().unwrap();
        for key in ["clearances", "classifications", "handlings", "priorities"] {
            assert!(!keys.contains_key(key), "{key} is a registry limit");
            let record = serde_json::json!({ "limits": { "reports": { key: [] } } });
            assert!(
                crate::directorates::m::records::from_json::<crate::RegistryRecord>(&record)
                    .is_err(),
                "{key} is accepted"
            );
        }
        assert!(
            crate::settings::schema("reports").is_none(),
            "no [reports] section"
        );
    }

    #[test]
    fn a_file_holding_the_limits_the_registry_record_replaced_is_refused_naming_it() {
        for text in [
            "[registry.limits.runs]\nrecords = 5\n",
            "[provider]\nloadout_bytes = 5\n",
            "[provider]\nlocation = \"x\"\nreplace_retry = 9\n",
            "[provider]\naccess_policy_bytes = \"none\"\n[registry.limits.held]\nresults = 100\n",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(FILE_NAME);
            std::fs::write(&path, text).unwrap();
            let refusal = Bootstrap::find(Some(&path)).unwrap_err().to_string();
            assert!(
                refusal.contains("the `registry` record"),
                "{text:?}: {refusal}"
            );
        }
        let kept = located(
            "[provider]\nlocation = \"x\"\npoll = 3\n[registry]\nheadquarters_lease = 30\n",
        );
        assert!(kept.value.provider.location.is_some());
    }

    #[test]
    fn how_long_a_replacement_waits_is_a_record_setting_and_is_not_reported() {
        let record = |value: serde_json::Value| {
            crate::directorates::m::records::from_json::<crate::RegistryRecord>(&value).unwrap()
        };
        assert_eq!(
            record(serde_json::json!({})).provider.replace_retry,
            crate::bounds::TimeLimit::secs(2)
        );
        let set = record(serde_json::json!({ "provider": { "replace_retry": 9 } }));
        assert_eq!(
            set.provider.replace_retry,
            crate::bounds::TimeLimit::secs(9)
        );
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_section("registry", &set)
            .unwrap();
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn a_table_or_field_this_release_does_not_declare_is_left_out_and_named() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(
            &path,
            "[registry]\nheadquarters_lease = 30\n\
             [watch.\"operation:X\"]\nagent = \"007\"\n\
             [station]\nbogus = 1\nid = \"hq\"\n",
        )
        .unwrap();
        let refusal = Bootstrap::find(Some(&path)).unwrap_err().to_string();
        assert!(
            refusal.contains("watch"),
            "the strict read still refuses: {refusal}"
        );

        let degraded = Bootstrap::find_degraded(Some(&path)).unwrap();
        let named: Vec<(&str, &str)> = degraded
            .refused
            .iter()
            .map(|field| (field.field.as_str(), field.reason.as_str()))
            .collect();
        assert_eq!(named.len(), 2, "{named:?}");
        assert!(
            named.iter().any(|(field, reason)| *field == "watch"
                && reason.contains("`[watch]` is now `[charge]`")),
            "{named:?}"
        );
        assert!(
            named.iter().any(|(field, _)| *field == "station.bogus"),
            "{named:?}"
        );
        assert!(degraded.refused.iter().all(|field| field.file == path));
        assert_eq!(
            degraded.value.station.id.as_deref(),
            Some("hq"),
            "the rest is read"
        );
        assert_eq!(
            degraded.value.registry.headquarters_lease(),
            std::time::Duration::from_secs(30)
        );

        // Anything but an undeclared field is still refused.
        std::fs::write(&path, "[station]\nid = 3\n").unwrap();
        assert!(Bootstrap::find_degraded(Some(&path)).is_err());
        std::fs::write(&path, "[station]\nid = \"a\"\n").unwrap();
        assert!(
            Bootstrap::find_degraded(Some(&path))
                .unwrap()
                .refused
                .is_empty()
        );
    }

    /// What each document does to the strict and the degraded read, as text.
    #[test]
    fn what_a_document_with_fields_this_release_moved_or_dropped_reads_as_is_fixed_text() {
        let cases: [(&str, &str); 9] = [
            ("a.cfg", "[registry.limits.held]\nresults = 5\n"),
            (
                "b.cfg",
                "[provider]\nloadout_bytes = 5\nreplace_retry = 2\nkept = 1\n",
            ),
            (
                "c.cfg",
                "[watch.\"operation:X\"]\nagent = \"007\"\n[station]\nbogus = 1\n",
            ),
            (
                "d.cfg",
                "[station.peers]\nlisten = \"127.0.0.1:0\"\nbogus = true\n[station]\nid = \"hq\"\n",
            ),
            (
                "e.json",
                "{\"station\": {\"id\": \"hq\", \"extra\": {\"deep\": 1}}, \"zz\": [1, 2]}",
            ),
            (
                "f.toml",
                "[unex]\nextra = 1\n[oo.chat]\nwidth = 480\n[oo]\nnumber = 1\n",
            ),
            ("g.yaml", "station:\n  id: hq\n  nothing: ~\nbogus: 1\n"),
            ("h.cfg", "[station]\nid = 3\nbogus = 1\n"),
            ("i.cfg", "[registry]\nheadquarters_lease = 30\n[nowhere]\n"),
        ];
        let mut text = String::new();
        for (name, document) in cases {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(name);
            std::fs::write(&path, document).unwrap();
            let scrub = |text: String| text.replace(&dir.path().display().to_string(), "<dir>");
            text.push_str(&format!("== {name}\n"));
            text.push_str(&match Bootstrap::find(Some(&path)) {
                Ok(read) => format!(
                    "strict ok station.id={:?} oo={}\n",
                    read.value.station.id,
                    serde_json::to_string(&read.value.oo).unwrap()
                ),
                Err(error) => scrub(format!("strict refused: {error}\n")),
            });
            text.push_str(&match Bootstrap::find_degraded(Some(&path)) {
                Ok(read) => {
                    let mut lines = format!(
                        "degraded ok station.id={:?} oo={}\n",
                        read.value.station.id,
                        serde_json::to_string(&read.value.oo).unwrap()
                    );
                    for field in &read.refused {
                        lines.push_str(&scrub(format!("  refused {field}\n")));
                    }
                    lines
                }
                Err(error) => scrub(format!("degraded refused: {error}\n")),
            });
        }
        crate::golden::check("bootstrap_documents.txt", &text);
    }

    #[test]
    fn the_record_reports_its_limits_outside_policy() {
        let record = crate::directorates::m::records::from_json::<crate::RegistryRecord>(
            &serde_json::json!({
                "provider": { "access_policy_bytes": null },
                "limits": { "held": { "results": 100 } },
            }),
        )
        .unwrap();
        assert_eq!(record.limits.held.results, crate::bounds::Limit::at(100));
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_section("registry", &record)
            .unwrap();
        assert!(
            findings
                .iter()
                .any(|f| f.key == "provider.access_policy_bytes"),
            "{findings:?}"
        );
    }
    #[test]
    fn the_gateway_reads_the_proxy_secret_floor_and_reports_a_lower_one() {
        let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
        let default = located("");
        assert_eq!(default.proxy_secret_min_bytes(), 32);
        assert!(
            policy
                .judge_unex_bootstrap(&crate::directorates::m::policies::UnexBootstrapKeys::of(
                    &default
                ))
                .unwrap()
                .is_empty()
        );
        let lowered = located("[unex]\nproxy_secret_min_bytes = 8\n");
        assert_eq!(lowered.proxy_secret_min_bytes(), 8);
        let findings = policy
            .judge_unex_bootstrap(&crate::directorates::m::policies::UnexBootstrapKeys::of(
                &lowered,
            ))
            .unwrap();
        assert!(
            findings
                .iter()
                .any(|f| f.key == "unex.proxy_secret_min_bytes"),
            "{findings:?}"
        );
    }

    #[test]
    fn the_gateway_reads_the_factor_key_floor_and_reports_a_lower_one() {
        let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
        let default = located("");
        assert_eq!(default.factor_key_min_bytes(), 32);
        let lowered = located("[unex]\nfactor_key_min_bytes = 8\n");
        assert_eq!(lowered.factor_key_min_bytes(), 8);
        let findings = policy
            .judge_unex_bootstrap(&crate::directorates::m::policies::UnexBootstrapKeys::of(
                &lowered,
            ))
            .unwrap();
        assert!(
            findings
                .iter()
                .any(|f| f.key == "unex.factor_key_min_bytes"),
            "{findings:?}"
        );
    }

    /// Every place a person writes a value, as `(path, its schema, whether it must be written)`.
    fn writable<'a>(
        path: &str,
        node: &'a serde_json::Value,
        found: &mut Vec<(String, &'a serde_json::Value, bool)>,
    ) {
        let required = |key: &str| {
            node.get("required")
                .and_then(|keys| keys.as_array())
                .is_some_and(|keys| keys.iter().any(|name| name == key))
        };
        if let Some(properties) = node.get("properties").and_then(|p| p.as_object()) {
            for (key, field) in properties {
                let at = format!("{path}.{key}");
                found.push((at.clone(), field, required(key)));
                writable(&at, field, found);
            }
        }
        if let Some(arms) = node.get("anyOf").and_then(|arms| arms.as_array()) {
            for arm in arms {
                writable(path, arm, found);
            }
        }
    }

    fn schema_of<T: Schema>() -> serde_json::Value {
        let schema = T::schema().unwrap();
        serde_json::to_value(guatiao_serde::Serializable::from(&schema)).unwrap()
    }

    /// The fields of `T` a person writes with no title, and those they may leave out with neither
    /// a schema default nor a description saying what the default is.
    fn undeclared<T: Schema>() -> Vec<String> {
        let schema = schema_of::<T>();
        let mut found = Vec::new();
        writable("", &schema, &mut found);
        found
            .into_iter()
            .filter(|(_, field, required)| {
                let says = |key: &str, words: &str| {
                    field
                        .get(key)
                        .and_then(|text| text.as_str())
                        .is_some_and(|text| text.contains(words))
                };
                !says("title", "")
                    || !(*required
                        || field.get("default").is_some()
                        || says("description", "Default:"))
            })
            .map(|(path, _, _)| path)
            .collect()
    }

    #[test]
    fn every_section_a_person_writes_declares_its_titles_and_defaults() {
        let schema = schema_of::<Bootstrap>();
        let mut found = Vec::new();
        writable("", &schema, &mut found);
        assert!(found.len() > 50, "the walk reached {}", found.len());
        // The Registry's limits alone are about a hundred; a walk that stopped early finds nothing.
        let mut registry = Vec::new();
        let registry_schema = schema_of::<crate::RegistryRecord>();
        writable("", &registry_schema, &mut registry);
        assert!(registry.len() > 100, "the walk reached {}", registry.len());
        assert_eq!(undeclared::<Bootstrap>(), Vec::<String>::new());
        assert_eq!(undeclared::<crate::RegistryRecord>(), Vec::<String>::new());
        assert_eq!(undeclared::<StationRuntime>(), Vec::<String>::new());
        assert_eq!(undeclared::<UnexRecord>(), Vec::<String>::new());
        assert_eq!(undeclared::<AssistantSettings>(), Vec::<String>::new());
        assert_eq!(undeclared::<RosterSettings>(), Vec::<String>::new());
        let mut station = Vec::new();
        let station_schema = schema_of::<StationRuntime>();
        writable("", &station_schema, &mut station);
        // Twenty tables of a few keys each; a walk that stopped at the record's own keys is short.
        assert!(station.len() > 130, "the walk reached {}", station.len());

        // The check itself, on one field of each kind it refuses.
        #[derive(ToValue, FromValue, Schema)]
        struct Undeclared {
            /// Nothing says what this one defaults to.
            #[schema(title = "Titled")]
            no_default: Option<String>,
            /// Default: it has one, and no title.
            no_title: Option<String>,
            /// Default: it has both.
            #[schema(title = "Both")]
            both: Option<String>,
            /// It must be written, so it needs no default.
            #[schema(title = "Written")]
            written: String,
        }
        assert_eq!(
            undeclared::<Undeclared>(),
            [".no_default".to_owned(), ".no_title".to_owned()]
        );
    }

    /// Every key `ai6.cfg` accepts, with why it is read before the configuration provider is
    /// reached. A runtime setting does not belong here: it is a record, edited live. A new key
    /// fails `the_bootstrap_holds_only_what_reaches_the_database` until it is listed with its reason.
    const BOOTSTRAP_KEYS: &[(&str, &str)] = &[
        (
            ".policies_file",
            "where the machine's limits on policies are, a path and nothing more, read before the provider is reached",
        ),
        (
            ".provider",
            "the table that says where the configuration provider is",
        ),
        (".provider.location", "where the configuration provider is"),
        (
            ".provider.password",
            "the database password, needed to connect",
        ),
        (
            ".provider.poll",
            "how often a process asks the provider for changes, set before the first ask",
        ),
        (
            ".provider.retry_first",
            "the wait before reopening a provider that is not up yet, set before it opens",
        ),
        (".provider.retry_factor", "growth of that wait"),
        (".provider.retry_longest", "longest of those waits"),
        (
            ".provider.retry_for",
            "how long to keep trying to open the provider",
        ),
        (".registry", "the table that says where the Registry is"),
        (".registry.location", "where the Registry is"),
        (
            ".registry.password",
            "the Registry database's password, needed to connect",
        ),
        (
            ".registry.headquarters_lease",
            "the lease is taken while starting, before any record is read",
        ),
        (
            ".registry.sqlite_busy_timeout",
            "applies to the connection as it opens",
        ),
        (
            ".registry.pool_size",
            "the connections are made as the database opens",
        ),
        (
            ".registry.statement_timeout",
            "applies to each connection as it opens",
        ),
        (
            ".registry.lock_timeout",
            "applies to each connection as it opens",
        ),
        (
            ".registry.idle_in_transaction_timeout",
            "applies to each connection as it opens",
        ),
        (
            ".registry.checkout_timeout",
            "the pool exists before any record is read",
        ),
        (".station", "the table naming this Station's process"),
        (".station.id", "the Station's own identity"),
        (".station.state_dir", "the host's state directory"),
        (".station.listen", "a bound listener has one address"),
        (
            ".station.plugins",
            "the table for provider libraries loaded at start",
        ),
        (
            ".station.plugins.paths",
            "where libraries are found, before any is loaded",
        ),
        (
            ".station.plugins.profile",
            "how libraries are verified, before any is loaded",
        ),
        (
            ".station.identity",
            "the table for the Station's certificate identity",
        ),
        (
            ".station.identity.dir",
            "the identity directory, read before the Station can sign in",
        ),
        (
            ".station.peers",
            "the table for the listener other Stations pair and speak through",
        ),
        (
            ".station.peers.listen",
            "a bound listener has one address, and the invitation must be reachable before any record is",
        ),
        (
            ".station.node",
            "the table for what only this host decides about its node",
        ),
        (
            ".station.node.headquarters",
            "which Stations this host's node accepts as Headquarters: read once at start, out of reach of anyone who can write the Registry",
        ),
        (
            ".station.node.headquarters_any",
            "whether an eligible Station is Headquarters without being named is the host's own choice, out of reach of anyone who can write the Registry",
        ),
        (
            ".station.node.in_process",
            "whether this host serves a node at all is the host's own choice, out of reach of anyone who can write the Registry",
        ),
        (".station.secrets", "the table for the host's secret files"),
        (
            ".station.secrets.dir",
            "the secrets directory, read before any record is",
        ),
        (".unex", "the table for the gateway process"),
        (".unex.url", "where a Station finds the gateway"),
        (
            ".unex.ca_file",
            "the CA a process trusts when it reaches the gateway",
        ),
        (
            ".unex.client_cert",
            "the certificate ai6ctl presents when it reaches the gateway",
        ),
        (
            ".unex.negotiate",
            "whether a client signs in by ticket, read before anybody is signed in",
        ),
        (
            ".unex.spn",
            "the service a client asks a ticket for, read before anybody is signed in",
        ),
        (
            ".unex.station_token",
            "the credential a Station presents to the gateway",
        ),
        (".unex.listen", "a bound listener has one address"),
        (
            ".unex.public_origin",
            "the origin the gateway is reached at, fixed while it runs",
        ),
        (
            ".unex.proxy_secret",
            "a secret reference read when the gateway starts",
        ),
        (
            ".unex.proxy_secret_min_bytes",
            "the floor for that secret, checked as it is read",
        ),
        (
            ".unex.factor_key",
            "a secret reference read when the gateway starts",
        ),
        (
            ".unex.factor_key_min_bytes",
            "the floor for that key, checked as it is read",
        ),
        (".unex.state_dir", "the gateway's state directory"),
        (
            ".unex.agent_link_identity",
            "the key the gateway proves itself with to relays, read when it starts",
        ),
        (
            ".unex.relay_key",
            "the key the gateway seals its mail with, read when it starts",
        ),
        (
            ".unex.browser_link_identity",
            "the key the gateway proves itself with to browsers, read when it starts",
        ),
        (
            ".unex.pages_key",
            "the key page cookies and view tokens are signed with, read when it starts",
        ),
        (
            ".unex.webtransport",
            "decides whether the UDP listener is bound at start",
        ),
        (
            ".unex.webtransport_listen",
            "a bound listener has one address",
        ),
        (
            ".unex.plugins",
            "the table for sign-in libraries loaded at start",
        ),
        (
            ".unex.plugins.paths",
            "where libraries are found, before any is loaded",
        ),
        (
            ".unex.plugins.profile",
            "how libraries are verified, before any is loaded",
        ),
        (".unex.access", "the table for the first chief"),
        (
            ".unex.access.chief",
            "seeds an empty access policy, so a lost policy cannot lock everyone out",
        ),
        (".unex.pages", "the table for the pages' own server"),
        (".unex.pages.dir", "the pages directory, created at start"),
        (
            ".unex.pages.origin",
            "the pages' origin, fixed while the gateway runs",
        ),
        (".unex.pages.listen", "a bound listener has one address"),
        (
            ".unex.link",
            "the table for the transports Station links are dialled on",
        ),
        (
            ".unex.link.webtransport",
            "a bound listener has one address, bound at start",
        ),
        (".unex.tls", "the table for the gateway's own certificate"),
        (
            ".unex.tls.certificate",
            "the certificate the listener is bound with",
        ),
        (".unex.tls.key", "the key the listener is bound with"),
        (".unex.liaison", "the table for the link listener"),
        (".unex.liaison.listen", "a bound listener has one address"),
        (
            ".unex.liaison.identity",
            "the link key, read when the listener starts",
        ),
        (".unex.liaison.poll", "the link's pace, read when it starts"),
        (
            ".unex.liaison.max_links",
            "slots allocated when the listener starts",
        ),
        (
            ".unex.liaison.plain_beyond_loopback",
            "decides how the listener binds",
        ),
        (".unex.liaison.peer", "peers the link dials when it starts"),
    ];

    #[test]
    fn the_bootstrap_holds_only_what_reaches_the_database() {
        let schema = schema_of::<Bootstrap>();
        let mut found = Vec::new();
        writable("", &schema, &mut found);
        // `oo` is Outer Office's own display preferences on this host, free-form here; a secret
        // reference's own fields (`provider`, `key`, `secret`) are one key, the reference.
        let references = [
            ".provider.password",
            ".registry.password",
            ".unex.agent_link_identity",
            ".unex.browser_link_identity",
            ".unex.factor_key",
            ".unex.liaison.identity",
            ".unex.pages_key",
            ".unex.proxy_secret",
            ".unex.station_token",
        ];
        let mut keys: Vec<&str> = found
            .iter()
            .map(|(path, _, _)| path.as_str())
            .filter(|path| *path != ".oo" && !path.starts_with(".oo."))
            .filter(|path| {
                !references.iter().any(|reference| {
                    path.strip_prefix(reference)
                        .is_some_and(|rest| rest.starts_with('.'))
                })
            })
            .collect();
        keys.sort_unstable();
        keys.dedup();
        let mut listed: Vec<&str> = BOOTSTRAP_KEYS.iter().map(|(path, _)| *path).collect();
        listed.sort_unstable();
        assert_eq!(
            keys, listed,
            "a bootstrap key was added or removed: a setting read while running is a record of the \
             configuration provider, not a key here; list a true bootstrap key in BOOTSTRAP_KEYS \
             with its reason"
        );
    }

    #[test]
    fn no_setting_is_required_by_the_file_itself() {
        let schema = schema_of::<Bootstrap>();
        fn required(path: &str, node: &serde_json::Value, found: &mut Vec<String>) {
            if node.get("required").is_some_and(|keys| {
                keys.as_array().is_some_and(|keys| !keys.is_empty()) && !path.contains("oo")
            }) {
                found.push(path.to_owned());
            }
            if let Some(properties) = node.get("properties").and_then(|p| p.as_object()) {
                for (key, field) in properties {
                    required(&format!("{path}.{key}"), field, found);
                }
            }
        }
        let mut found = Vec::new();
        required("", &schema, &mut found);
        assert_eq!(found, Vec::<String>::new());
        Bootstrap::from_value(&format::parse(Path::new("a.toml"), "").unwrap()).unwrap();
    }

    #[test]
    fn relative_paths_and_locations_resolve_beside_the_file() {
        let dir = Path::new("/srv/ai6");
        assert_eq!(
            location_beside(dir, "config"),
            dir.join("config").display().to_string()
        );
        assert_eq!(
            location_beside(dir, "sqlite:ai6.db?mode=rw"),
            format!("sqlite:{}?mode=rw", dir.join("ai6.db").display())
        );
        assert_eq!(
            location_beside(dir, "postgres://db/ai6"),
            "postgres://db/ai6"
        );
    }
}
