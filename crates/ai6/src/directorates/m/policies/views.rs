//! The keys of a stored record that a policy judges, for a family whose own type carries more
//! than a policy reads: private fields, free-form settings and tables keyed by name. A view reads
//! the same stored record (a key it does not name is skipped) and describes only the keys a rule
//! may name.

use std::net::IpAddr;

use coqui_peer::Digest;
use guatiao::{FromValue, Schema, ToValue, TryAsRef, Value};

use crate::bootstrap::{
    Bootstrap, DEFAULT_FACTOR_KEY_MIN_BYTES, DEFAULT_POOL_SIZE, DEFAULT_PROXY_SECRET_MIN_BYTES,
    DEFAULT_SQLITE_BUSY_TIMEOUT, Located, SecretRef,
};
use crate::bounds::{Limit, Seconds, TimeLimit};
use crate::directorates::m::approvals::{DEFAULT_PROTECTED, GreenInkCoalesce, GreenInkPolicy};
use crate::directorates::m::assistant::{
    AssistantDeskLimits, AssistantExternalLimits, AssistantGatewayLimits, AssistantLimits,
    AssistantOwnAgentLimits, AssistantPageLimits,
};
use crate::directorates::m::compartments::CompartmentLimits;
use crate::directorates::m::harness::{HarnessPolicy, ProjectSettings};
use crate::directorates::m::issues::IssuePolicy;
use crate::directorates::m::policies::facts::NetworkReach;
use crate::directorates::m::review::DEFAULT_REVIEWER_TIMEOUT_SECS;
use crate::directorates::m::theaters::{CableReach, Theater, TheaterAccess};
use crate::directorates::m::vetting::{VettingPolicy, VettingScope};
use crate::directorates::q::AccountPool;
use crate::directorates::registry::cables::CrossOperation;
use crate::directorates::registry::store::DEFAULT_LEASE;
#[cfg(any(feature = "sqlite", feature = "postgres"))]
use coqui_db::location::redact;
#[cfg(any(feature = "sqlite", feature = "postgres"))]
use coqui_db::{Location, TlsMode};

/// Whether `location` names a PostgreSQL server, even one whose parameters the layer refuses.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
fn is_postgres(location: &str) -> bool {
    location.starts_with("postgres://") || location.starts_with("postgresql://")
}

/// How a bootstrap secret reference supplies its secret.
#[non_exhaustive]
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub enum SecretRefKind {
    /// No reference configured.
    #[default]
    #[map(rename = "none")]
    None,
    /// Read from a file or another configured provider.
    #[map(rename = "file")]
    File,
    /// Read from a process environment variable.
    #[map(rename = "env")]
    Env,
    /// Written inline in the configuration file.
    #[map(rename = "inline")]
    Inline,
    /// Named `[secret.<name>]` in the shared configuration.
    #[map(rename = "named")]
    Named,
}

impl SecretRefKind {
    /// Classifies `secret` as a policy rule reads it.
    #[must_use]
    pub fn of(secret: Option<&SecretRef>) -> Self {
        match secret {
            None => Self::None,
            Some(SecretRef::Provider(source)) => match source.provider.as_str() {
                "env" => Self::Env,
                "inline" => Self::Inline,
                _ => Self::File,
            },
            Some(SecretRef::Named(_)) => Self::Named,
        }
    }
}

/// TLS verification for a SQL bootstrap location.
#[non_exhaustive]
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub enum SqlTls {
    /// Local storage or a verified PostgreSQL connection (`sslmode=verify-full` or equivalent).
    #[default]
    #[map(rename = "none_or_verified")]
    NoneOrVerified,
    /// Encrypted PostgreSQL without certificate verification (`sslmode=require`).
    #[map(rename = "require")]
    Require,
    /// Unencrypted PostgreSQL connection (`sslmode=disable`).
    #[map(rename = "disable")]
    Disable,
}

impl SqlTls {
    /// Classifies `location` when it is a PostgreSQL URL, else [`SqlTls::NoneOrVerified`].
    #[must_use]
    pub fn of(location: Option<&str>) -> Self {
        #[cfg(any(feature = "sqlite", feature = "postgres"))]
        {
            let Some(location) = location.filter(|loc| is_postgres(loc)) else {
                return Self::NoneOrVerified;
            };
            match Location::parse(location).map(|location| location.tls_mode()) {
                Ok(TlsMode::Disable) => Self::Disable,
                Ok(TlsMode::Require) => Self::Require,
                // A mode the layer refuses is no downgrade; opening the database says so.
                _ => Self::NoneOrVerified,
            }
        }
        #[cfg(not(any(feature = "sqlite", feature = "postgres")))]
        {
            let _ = location;
            Self::NoneOrVerified
        }
    }
}

fn sql_password_in_url(location: Option<&str>) -> bool {
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    {
        location
            .filter(|loc| is_postgres(loc))
            .is_some_and(|loc| redact(loc) != loc)
    }
    #[cfg(not(any(feature = "sqlite", feature = "postgres")))]
    {
        let _ = location;
        false
    }
}

/// The `[provider]` keys of a bootstrap file a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct BootstrapProviderKeys {
    /// How the database password is supplied.
    #[map(default)]
    pub password: SecretRefKind,
    /// TLS mode on a PostgreSQL location.
    #[map(default)]
    pub sql_tls: SqlTls,
    /// Whether the PostgreSQL password is embedded in the URL.
    #[map(default)]
    pub sql_password_in_url: bool,
}

/// The `[registry]` keys of a bootstrap file a policy judges.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct BootstrapRegistryKeys {
    /// How the database password is supplied.
    #[map(default)]
    pub password: SecretRefKind,
    /// Seconds a SQLite connection waits for another's lock.
    #[map(default = Seconds::new(DEFAULT_SQLITE_BUSY_TIMEOUT.as_secs()))]
    #[builder(rank = "descending")]
    pub sqlite_busy_timeout: Seconds,
    /// Connections a database keeps.
    #[map(default = DEFAULT_POOL_SIZE as u64)]
    #[builder(rank = "descending")]
    pub pool_size: u64,
    /// Seconds a PostgreSQL statement may run.
    #[map(default = Seconds(DEFAULT_LEASE / 4))]
    #[builder(rank = "descending")]
    pub statement_timeout: Seconds,
    /// Seconds a PostgreSQL statement waits for a lock.
    #[map(default = Seconds(DEFAULT_LEASE / 4))]
    #[builder(rank = "descending")]
    pub lock_timeout: Seconds,
    /// Seconds PostgreSQL leaves a transaction open and idle.
    #[map(default = Seconds(DEFAULT_LEASE / 4))]
    #[builder(rank = "descending")]
    pub idle_in_transaction_timeout: Seconds,
    /// Seconds a call waits for a free connection; none waits as long as it takes.
    #[map(default = TimeLimit::UNBOUNDED)]
    #[builder(rank = "descending")]
    pub checkout_timeout: TimeLimit,
    /// TLS mode on a PostgreSQL location.
    #[map(default)]
    pub sql_tls: SqlTls,
    /// Whether the PostgreSQL password is embedded in the URL.
    #[map(default)]
    pub sql_password_in_url: bool,
}

impl Default for BootstrapRegistryKeys {
    fn default() -> Self {
        Self {
            password: SecretRefKind::default(),
            sqlite_busy_timeout: Seconds::new(DEFAULT_SQLITE_BUSY_TIMEOUT.as_secs()),
            pool_size: DEFAULT_POOL_SIZE as u64,
            statement_timeout: Seconds(DEFAULT_LEASE / 4),
            lock_timeout: Seconds(DEFAULT_LEASE / 4),
            idle_in_transaction_timeout: Seconds(DEFAULT_LEASE / 4),
            checkout_timeout: TimeLimit::UNBOUNDED,
            sql_tls: SqlTls::default(),
            sql_password_in_url: false,
        }
    }
}

/// The `[unex]` keys of a Station's bootstrap file a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct BootstrapUnexKeys {
    /// How the Universal Exports Station token is supplied.
    #[map(default)]
    pub station_token: SecretRefKind,
    /// Custom CA PEM path trusted alongside public roots.
    pub ca_file: Option<String>,
}

/// The keys of the Station's bootstrap file (`bootstrap` section).
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct BootstrapKeys {
    /// `[provider]`.
    #[map(default)]
    pub provider: BootstrapProviderKeys,
    /// `[registry]`.
    #[map(default)]
    pub registry: BootstrapRegistryKeys,
    /// `[unex]`.
    #[map(default)]
    pub unex: BootstrapUnexKeys,
}

impl BootstrapKeys {
    /// Extracts the judged keys of a located Station `bootstrap`.
    #[must_use]
    pub fn of(located: &Located<Bootstrap>) -> Self {
        let provider_loc = located.provider_location().ok();
        let registry_loc = located.registry_location().ok();
        Self::from_parts(
            &located.value,
            provider_loc
                .as_deref()
                .or(located.value.provider.location.as_deref()),
            registry_loc
                .as_deref()
                .or(located.value.registry.location.as_deref()),
        )
    }

    /// Extracts the judged keys of a raw `Bootstrap` with optional resolved locations.
    #[must_use]
    pub fn from_bootstrap(bootstrap: &Bootstrap) -> Self {
        Self::from_parts(
            bootstrap,
            bootstrap.provider.location.as_deref(),
            bootstrap
                .registry
                .location
                .as_deref()
                .or(bootstrap.provider.location.as_deref()),
        )
    }

    fn from_parts(
        bootstrap: &Bootstrap,
        provider_loc: Option<&str>,
        registry_loc: Option<&str>,
    ) -> Self {
        Self {
            provider: BootstrapProviderKeys {
                password: SecretRefKind::of(bootstrap.provider.password.as_ref()),
                sql_tls: SqlTls::of(provider_loc),
                sql_password_in_url: sql_password_in_url(provider_loc),
            },
            registry: BootstrapRegistryKeys {
                password: SecretRefKind::of(bootstrap.registry.password.as_ref()),
                sqlite_busy_timeout: Seconds::new(
                    bootstrap.registry.sqlite_busy_timeout().as_secs(),
                ),
                pool_size: bootstrap.registry.pool_size() as u64,
                statement_timeout: Seconds(bootstrap.registry.statement_timeout()),
                lock_timeout: Seconds(bootstrap.registry.lock_timeout()),
                idle_in_transaction_timeout: Seconds(
                    bootstrap.registry.idle_in_transaction_timeout(),
                ),
                checkout_timeout: bootstrap
                    .registry
                    .checkout_timeout()
                    .map_or(TimeLimit::UNBOUNDED, TimeLimit::at),
                sql_tls: SqlTls::of(registry_loc),
                sql_password_in_url: sql_password_in_url(registry_loc),
            },
            unex: BootstrapUnexKeys {
                station_token: SecretRefKind::of(bootstrap.unex.station_token.as_ref()),
                ca_file: bootstrap
                    .unex
                    .ca_file
                    .as_ref()
                    .map(|p| p.display().to_string()),
            },
        }
    }
}

/// `[unex.liaison]` keys in `unex_bootstrap`.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct UnexBootstrapLiaisonKeys {
    /// Whether `ws://` listeners or dials are allowed beyond loopback.
    #[map(default)]
    pub plain_beyond_loopback: bool,
}

/// `[unex]` keys in `unex_bootstrap`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct UnexBootstrapUnexKeys {
    /// How the Station channel credential is supplied.
    #[map(default)]
    pub station_token: SecretRefKind,
    /// How the reverse-proxy secret is supplied.
    #[map(default)]
    pub proxy_secret: SecretRefKind,
    /// How the one-time code sealing key is supplied.
    #[map(default)]
    pub factor_key: SecretRefKind,
    /// Whether WebTransport is enabled on browser links.
    #[map(default)]
    pub webtransport: bool,
    /// Minimum bytes for `factor_key`.
    #[map(default = DEFAULT_FACTOR_KEY_MIN_BYTES)]
    #[builder(rank = "ascending")]
    pub factor_key_min_bytes: u64,
    /// Minimum bytes for `proxy_secret`.
    #[map(default = DEFAULT_PROXY_SECRET_MIN_BYTES)]
    #[builder(rank = "ascending")]
    pub proxy_secret_min_bytes: u64,
    /// `[unex.liaison]`.
    #[map(default)]
    pub liaison: UnexBootstrapLiaisonKeys,
    /// Whether `[unex] listen` binds beyond loopback without gateway TLS configured.
    #[map(default)]
    pub listen_beyond_loopback_without_tls: bool,
    /// Whether `[unex.pages] listen` binds beyond `127.0.0.1` when pages have their own origin.
    #[map(default)]
    pub pages_listen_beyond_loopback: bool,
}

impl Default for UnexBootstrapUnexKeys {
    fn default() -> Self {
        Self {
            station_token: SecretRefKind::default(),
            proxy_secret: SecretRefKind::default(),
            factor_key: SecretRefKind::default(),
            webtransport: false,
            factor_key_min_bytes: DEFAULT_FACTOR_KEY_MIN_BYTES,
            proxy_secret_min_bytes: DEFAULT_PROXY_SECRET_MIN_BYTES,
            liaison: UnexBootstrapLiaisonKeys::default(),
            listen_beyond_loopback_without_tls: false,
            pages_listen_beyond_loopback: false,
        }
    }
}

/// The keys of the gateway's bootstrap file (`unex_bootstrap` section).
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct UnexBootstrapKeys {
    /// `[provider]`.
    #[map(default)]
    pub provider: BootstrapProviderKeys,
    /// `[registry]`.
    #[map(default)]
    pub registry: BootstrapRegistryKeys,
    /// `[unex]`.
    #[map(default)]
    pub unex: UnexBootstrapUnexKeys,
}

impl UnexBootstrapKeys {
    /// Extracts the judged keys of a located gateway `bootstrap`.
    #[must_use]
    pub fn of(located: &Located<Bootstrap>) -> Self {
        let provider_loc = located.provider_location().ok();
        let registry_loc = located.unex_registry_location().ok();
        let listen = located.unex_listen();
        let has_tls =
            located.value.unex.tls.certificate.is_some() && located.value.unex.tls.key.is_some();
        let pages_listen = located.pages_listen();
        let pages_beyond = located.value.unex.pages.origin.is_some()
            && pages_listen.ip() != IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        Self::from_parts(
            &located.value,
            provider_loc
                .as_deref()
                .or(located.value.provider.location.as_deref()),
            registry_loc
                .as_deref()
                .or(located.value.registry.location.as_deref()),
            !listen.ip().is_loopback() && !has_tls,
            pages_beyond,
        )
    }

    /// Extracts the judged keys from a raw `Bootstrap`.
    #[must_use]
    pub fn from_bootstrap(bootstrap: &Bootstrap) -> Self {
        let listen = bootstrap
            .unex
            .listen
            .unwrap_or(crate::bootstrap::DEFAULT_UNEX_LISTEN);
        let has_tls = bootstrap.unex.tls.certificate.is_some() && bootstrap.unex.tls.key.is_some();
        let pages_listen = bootstrap
            .unex
            .pages
            .listen
            .unwrap_or(crate::bootstrap::DEFAULT_PAGES_LISTEN);
        let pages_beyond = bootstrap.unex.pages.origin.is_some()
            && pages_listen.ip() != IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        Self::from_parts(
            bootstrap,
            bootstrap.provider.location.as_deref(),
            bootstrap
                .registry
                .location
                .as_deref()
                .or(bootstrap.provider.location.as_deref()),
            !listen.ip().is_loopback() && !has_tls,
            pages_beyond,
        )
    }

    fn from_parts(
        bootstrap: &Bootstrap,
        provider_loc: Option<&str>,
        registry_loc: Option<&str>,
        listen_beyond_loopback_without_tls: bool,
        pages_listen_beyond_loopback: bool,
    ) -> Self {
        Self {
            provider: BootstrapProviderKeys {
                password: SecretRefKind::of(bootstrap.provider.password.as_ref()),
                sql_tls: SqlTls::of(provider_loc),
                sql_password_in_url: sql_password_in_url(provider_loc),
            },
            registry: BootstrapRegistryKeys {
                password: SecretRefKind::of(bootstrap.registry.password.as_ref()),
                sqlite_busy_timeout: Seconds::new(
                    bootstrap.registry.sqlite_busy_timeout().as_secs(),
                ),
                pool_size: bootstrap.registry.pool_size() as u64,
                statement_timeout: Seconds(bootstrap.registry.statement_timeout()),
                lock_timeout: Seconds(bootstrap.registry.lock_timeout()),
                idle_in_transaction_timeout: Seconds(
                    bootstrap.registry.idle_in_transaction_timeout(),
                ),
                checkout_timeout: bootstrap
                    .registry
                    .checkout_timeout()
                    .map_or(TimeLimit::UNBOUNDED, TimeLimit::at),
                sql_tls: SqlTls::of(registry_loc),
                sql_password_in_url: sql_password_in_url(registry_loc),
            },
            unex: UnexBootstrapUnexKeys {
                station_token: SecretRefKind::of(bootstrap.unex.station_token.as_ref()),
                proxy_secret: SecretRefKind::of(bootstrap.unex.proxy_secret.as_ref()),
                factor_key: SecretRefKind::of(bootstrap.unex.factor_key.as_ref()),
                webtransport: bootstrap.unex.webtransport,
                factor_key_min_bytes: bootstrap
                    .unex
                    .factor_key_min_bytes
                    .unwrap_or(DEFAULT_FACTOR_KEY_MIN_BYTES),
                proxy_secret_min_bytes: bootstrap
                    .unex
                    .proxy_secret_min_bytes
                    .unwrap_or(DEFAULT_PROXY_SECRET_MIN_BYTES),
                liaison: UnexBootstrapLiaisonKeys {
                    plain_beyond_loopback: bootstrap.unex.liaison.plain_beyond_loopback
                        == Some(true),
                },
                listen_beyond_loopback_without_tls,
                pages_listen_beyond_loopback,
            },
        }
    }
}

/// The keys of a `pool` record a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct PoolKeys {
    /// Whether accounts in the pool may hold credentials inline in the record.
    #[schema(title = "Allow inline credentials")]
    #[map(default)]
    pub allow_inline_credentials: bool,
    /// Network reach granted to Moneypenny's runs on this pool's accounts.
    #[schema(title = "Assistant network reach")]
    #[map(default)]
    pub assistant_network: NetworkReach,
}

impl PoolKeys {
    /// Normalizes `pool` for policy judgement.
    #[must_use]
    pub fn of(pool: &AccountPool) -> Self {
        Self {
            allow_inline_credentials: pool.allows_inline_credentials(),
            assistant_network: pool
                .assistant_network_policy()
                .map_or(NetworkReach::None, |policy| {
                    NetworkReach::of(policy, pool.assistant_hosts())
                }),
        }
    }
}

/// The keys of a `theater` record a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct TheaterKeys {
    /// Whether an SSH Theater without a pinned host key accepts one at first contact.
    #[map(default)]
    pub ssh_trust_on_first_use: bool,
    /// Custom runner command on a `local` Theater.
    pub local_runner_command: Option<String>,
    /// Custom runner state directory on a `local` Theater.
    pub local_runner_state_dir: Option<String>,
    /// Whether a Run must reach its Cable endpoint (`cables`).
    #[map(default)]
    pub cables: CableReach,
}

impl TheaterKeys {
    /// Normalizes `theater` for policy judgement.
    #[must_use]
    pub fn of(theater: &Theater) -> Self {
        let ssh_trust_on_first_use = matches!(
            &theater.access,
            TheaterAccess::Ssh(ssh) if ssh.trust_on_first_use && ssh.host_key.is_none()
        );
        let (local_runner_command, local_runner_state_dir) =
            if matches!(theater.access, TheaterAccess::Local) {
                match &theater.runner {
                    Some(runner) => (runner.command.clone(), runner.state_dir.clone()),
                    None => (None, None),
                }
            } else {
                (None, None)
            };
        Self {
            ssh_trust_on_first_use,
            local_runner_command,
            local_runner_state_dir,
            cables: theater.cables,
        }
    }
}

/// The digest algorithm of a harness settings pin, if one is set.
#[non_exhaustive]
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub enum PinDigest {
    /// No pin set.
    #[default]
    #[map(rename = "none")]
    None,
    /// SHA-256 digest.
    #[map(rename = "sha256")]
    Sha256,
    /// SHA-1 digest.
    #[map(rename = "sha1")]
    Sha1,
    /// MD5 digest.
    #[map(rename = "md5")]
    Md5,
}

impl PinDigest {
    fn of_digest(digest: Digest) -> Self {
        match digest {
            Digest::Sha1 => Self::Sha1,
            Digest::Md5 => Self::Md5,
            Digest::Sha256 => Self::Sha256,
            _ => Self::Sha256,
        }
    }
}

/// `[operation.<id>.harness]` keys a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct HarnessKeys {
    /// Whether checkout harness settings are ignored, pinned or loaded directly.
    #[map(default)]
    pub project_settings: ProjectSettings,
    /// Digest algorithm used by `harness.pin`.
    #[map(default)]
    pub pin_digest: PinDigest,
}

impl HarnessKeys {
    /// Normalizes `harness` for policy judgement.
    #[must_use]
    pub fn of(harness: &HarnessPolicy) -> Self {
        Self {
            project_settings: harness.project_settings,
            pin_digest: harness
                .pin
                .map_or(PinDigest::None, |pin| PinDigest::of_digest(pin.digest())),
        }
    }
}

/// `[operation.<id>.green_ink]` keys a policy judges.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct GreenInkKeys {
    /// How repeated green ink requests are coalesced.
    #[map(default = GreenInkCoalesce::Incident)]
    pub coalesce: GreenInkCoalesce,
    /// Whether an open green ink decision pauses the Mission route.
    #[map(default = true)]
    pub pause_lane: bool,
    /// Whether `issue-*` steps must target issues linked to the Mission.
    #[map(default = true)]
    pub check_issue_links: bool,
    /// Clearances whose Agents may request green ink.
    #[map(default = default_requesters())]
    pub requesters: Vec<String>,
    /// Steps permitted without green ink (`<clearance>.<kind>`).
    #[map(default)]
    pub unattended: Vec<String>,
    /// Default protected branch/tag patterns omitted from `protected`.
    #[map(default)]
    pub protected_missing: Vec<String>,
    /// Kinds of step the Operation's charge decides (`charge_decides`), less the kinds it asks a
    /// person for (`person`).
    #[map(default = default_charge_decides())]
    pub charge_decides: Vec<String>,
    /// Whether a request that expires undecided is asked again (`re_ask`) before it parks, as the
    /// Operation's charge has it. Set from the charge, which the Operation's own record does not
    /// hold.
    #[map(default = true)]
    pub re_asks_on_expiry: bool,
}

fn default_charge_decides() -> Vec<String> {
    let mut kinds = GreenInkPolicy::default()
        .charge_kinds()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    kinds.sort();
    kinds
}

fn default_requesters() -> Vec<String> {
    vec!["field".to_owned(), "00".to_owned()]
}

impl Default for GreenInkKeys {
    fn default() -> Self {
        Self::of(&GreenInkPolicy::default())
    }
}

impl GreenInkKeys {
    /// Normalizes a resolved [`GreenInkPolicy`] for policy judgement.
    #[must_use]
    pub fn of(policy: &GreenInkPolicy) -> Self {
        let mut requesters: Vec<String> = policy.requesters().map(str::to_owned).collect();
        requesters.sort();
        let mut unattended = Vec::new();
        for (clearance, kinds) in policy.unattended() {
            for kind in kinds {
                unattended.push(format!("{clearance}.{kind}"));
            }
        }
        let protected_missing = DEFAULT_PROTECTED
            .iter()
            .filter(|pattern| !policy.protected().iter().any(|listed| listed == *pattern))
            .map(|pattern| (*pattern).to_owned())
            .collect();
        Self {
            coalesce: policy.coalesce(),
            pause_lane: policy.pause_lane(),
            check_issue_links: policy.check_issue_links(),
            requesters,
            unattended,
            protected_missing,
            charge_decides: {
                let mut kinds: Vec<String> = policy.charge_kinds().map(str::to_owned).collect();
                kinds.sort();
                kinds
            },
            re_asks_on_expiry: true,
        }
    }
}

/// `[operation.<id>.quarantine]` keys a policy judges.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct QuarantineKeys {
    /// Whether a quarantine of an Agent here lifts by itself once its window passes with no
    /// new incident.
    #[map(default = true)]
    pub lifts_itself: bool,
}

impl Default for QuarantineKeys {
    fn default() -> Self {
        Self::of(&crate::directorates::medical::quarantine::QuarantinePolicy::default())
    }
}

impl QuarantineKeys {
    /// Normalizes a resolved quarantine policy for policy judgement.
    #[must_use]
    pub fn of(policy: &crate::directorates::medical::quarantine::QuarantinePolicy) -> Self {
        Self {
            lifts_itself: policy.lift_after_secs > 0,
        }
    }
}

/// `[operation.<id>.vetting]` keys a policy judges.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct VettingKeys {
    /// Whether brief vetting is enabled.
    #[map(default = true)]
    pub enabled: bool,
    /// Maximum brief size in bytes passed without holding.
    #[builder(rank = "descending")]
    pub max_brief_bytes: Limit,
    /// Untrusted briefs vetted per rolling hour.
    #[builder(rank = "descending")]
    pub max_per_hour: Limit,
    /// Untrusted briefs vetted per Source per rolling hour.
    #[builder(rank = "descending")]
    pub max_per_source_per_hour: Limit,
    /// Whether duplicate briefs are held.
    #[map(default = true)]
    pub duplicates: bool,
    /// Whether briefs are held past the day's spend limit.
    #[map(default = true)]
    pub budget: bool,
    /// Which briefs are screened.
    #[map(default)]
    pub screening: VettingScope,
    /// Whether hidden HTML comments in screened text are held.
    #[map(default = true)]
    pub html_comments: bool,
    /// Which briefs the Chief of Staff reviews.
    #[map(default)]
    pub review: VettingScope,
    /// Proposal reviews per rolling hour.
    #[builder(rank = "descending")]
    pub max_proposal_reviews_per_hour: Limit,
    /// Proposal reviews per Run per rolling hour.
    #[builder(rank = "descending")]
    pub max_proposal_reviews_per_run_per_hour: Limit,
    /// Whether the Operation's charge settles briefs held for a duplicate, the rate or landed work.
    #[map(default = true)]
    pub charge_settles_held: bool,
    /// Days the class authorisations the Station ships last; 0 ships none.
    #[map(default = crate::directorates::m::vetting::DEFAULT_SHIPPED_CLASS_DAYS)]
    pub shipped_class_days: u64,
}

impl Default for VettingKeys {
    fn default() -> Self {
        Self::of(&VettingPolicy::default())
    }
}

impl VettingKeys {
    /// Normalizes `policy` for policy judgement; when disabled, only `enabled = false` differs
    /// from the defaults.
    #[must_use]
    pub fn of(policy: &VettingPolicy) -> Self {
        let d = VettingPolicy::default();
        let opt_limit = |v: Option<u32>| v.map_or(Limit::UNBOUNDED, |n| Limit::at(u64::from(n)));
        if !policy.enabled {
            return Self {
                enabled: false,
                max_brief_bytes: Limit::at(d.max_brief_bytes as u64),
                max_per_hour: opt_limit(d.max_per_hour),
                max_per_source_per_hour: opt_limit(d.max_per_source_per_hour),
                duplicates: d.duplicates,
                budget: d.budget,
                screening: d.screening,
                html_comments: d.html_comments,
                review: d.review,
                max_proposal_reviews_per_hour: opt_limit(d.max_proposal_reviews_per_hour),
                max_proposal_reviews_per_run_per_hour: opt_limit(
                    d.max_proposal_reviews_per_run_per_hour,
                ),
                charge_settles_held: policy.charge_settles_held,
                shipped_class_days: policy.shipped_class_days,
            };
        }
        Self {
            enabled: true,
            max_brief_bytes: Limit::at(policy.max_brief_bytes as u64),
            max_per_hour: opt_limit(policy.max_per_hour),
            max_per_source_per_hour: opt_limit(policy.max_per_source_per_hour),
            duplicates: policy.duplicates,
            budget: policy.budget,
            screening: policy.screening,
            html_comments: policy.html_comments,
            review: policy.review,
            max_proposal_reviews_per_hour: opt_limit(policy.max_proposal_reviews_per_hour),
            max_proposal_reviews_per_run_per_hour: opt_limit(
                policy.max_proposal_reviews_per_run_per_hour,
            ),
            charge_settles_held: policy.charge_settles_held,
            shipped_class_days: policy.shipped_class_days,
        }
    }
}

/// The `[cables]` record keys a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct CableKeys {
    /// What it takes for a Cable to reach an Agent of another Operation.
    #[schema(title = "A Cable reaches another Operation by")]
    #[map(default)]
    pub cross_operation: CrossOperation,
}

impl CableKeys {
    /// Normalizes `cables` for policy judgement.
    #[must_use]
    pub fn of(cables: &crate::directorates::registry::cables::CableConfig) -> Self {
        Self {
            cross_operation: cables.cross_operation(),
        }
    }
}

/// The keys of the `assistant` record a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct AssistantKeys {
    /// Whether every conversation with her is private work.
    #[schema(title = "Keep conversations private")]
    #[map(default = true)]
    pub conversations_private: bool,
    /// Whether her harness runs on a Station running elevated or as root.
    #[schema(title = "Run on an elevated Station")]
    #[map(default)]
    pub allow_elevated: bool,
    /// Whether her scripts run without a sandbox where the harness has none.
    #[schema(title = "Run scripts without the sandbox")]
    #[map(default)]
    pub unsandboxed_scripts: bool,
    /// Whether her skills may grant her tools, register hooks and run commands as they load.
    #[schema(title = "Let skills ask for tools")]
    #[map(default)]
    pub skills_allow_tools: bool,
    /// `[assistant.limits]`.
    #[schema(title = "Messages")]
    #[map(default)]
    pub limits: AssistantLimits,
    /// `[assistant.desk]`.
    #[schema(title = "Her desk on each Station")]
    #[map(default)]
    pub desk: AssistantDeskLimits,
    /// `[assistant.gateway]`.
    #[schema(title = "Her conversations")]
    #[map(default)]
    pub gateway: AssistantGatewayLimits,
    /// `[assistant.pages]`.
    #[schema(title = "Her pages")]
    #[map(default)]
    pub pages: AssistantPageLimits,
    /// `[assistant.own_agent]`.
    #[schema(title = "Links to people's own agents")]
    #[map(default)]
    pub own_agent: AssistantOwnAgentLimits,
    /// `[assistant.external]`.
    #[schema(title = "Assistants outside AI6")]
    #[map(default)]
    pub external: AssistantExternalLimits,
}

impl AssistantKeys {
    /// Normalizes `assistant` for policy judgement.
    #[must_use]
    pub fn of(assistant: &crate::directorates::m::assistant::AssistantSettings) -> Self {
        Self {
            conversations_private: assistant.conversations_private(),
            allow_elevated: assistant.allow_elevated(),
            unsandboxed_scripts: assistant.unsandboxed_scripts(),
            skills_allow_tools: assistant.skills_allow_tools(),
            limits: assistant.limits().clone(),
            desk: assistant.desk().clone(),
            gateway: assistant.gateway().clone(),
            pages: assistant.pages().clone(),
            own_agent: assistant.own_agent().clone(),
            external: assistant.external().clone(),
        }
    }
}

/// The keys of a `compartment` record a policy judges.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct CompartmentKeys {
    /// `[compartment.<id>.limits]`.
    #[schema(title = "Limits")]
    #[map(default)]
    pub limits: CompartmentLimits,
}

impl CompartmentKeys {
    /// Normalizes `compartment` for policy judgement.
    #[must_use]
    pub fn of(compartment: &crate::directorates::m::compartments::Compartment) -> Self {
        Self {
            limits: compartment.limits,
        }
    }
}

/// The keys of a `review` record a policy judges.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct ReviewKeys {
    /// The share of the panel's weight that must pass.
    #[schema(title = "Weight that must pass")]
    #[map(default = 1.0)]
    #[builder(rank = "ascending")]
    pub pass_at: f64,
    /// Seconds a reviewer has to answer; 0 lets one never answer.
    #[schema(title = "A reviewer answers within", format = "seconds")]
    #[map(default = DEFAULT_REVIEWER_TIMEOUT_SECS)]
    #[builder(rank = "ascending")]
    pub reviewer_timeout_secs: u64,
}

impl Default for ReviewKeys {
    fn default() -> Self {
        Self {
            pass_at: 1.0,
            reviewer_timeout_secs: DEFAULT_REVIEWER_TIMEOUT_SECS,
        }
    }
}

impl ReviewKeys {
    /// Normalizes `review` for policy judgement.
    #[must_use]
    pub fn of(review: &crate::directorates::m::review::ReviewPolicy) -> Self {
        Self {
            pass_at: review.pass_at,
            reviewer_timeout_secs: review.reviewer_timeout_secs,
        }
    }
}

/// The keys of an `operation` record a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct OperationKeys {
    /// `[operation.<id>.issues]`: what its Agents may write to a tracker.
    #[schema(title = "Issues")]
    #[map(default)]
    pub issues: IssuePolicy,
    /// `[operation.<id>.green_ink]`: which steps need approval.
    #[schema(title = "Green ink")]
    #[map(default)]
    pub green_ink: GreenInkKeys,
    /// `[operation.<id>.harness]`: checkout harness settings policy.
    #[schema(title = "Harness settings")]
    #[map(default)]
    pub harness: HarnessKeys,
    /// `[operation.<id>.vetting]`: brief vetting policy.
    #[schema(title = "Vetting")]
    #[map(default)]
    pub vetting: VettingKeys,
    /// `[operation.<id>.quarantine]`: when a quarantine lifts.
    #[schema(title = "Quarantine")]
    #[map(default)]
    pub quarantine: QuarantineKeys,
}

impl OperationKeys {
    /// These keys with what the Operation's charge says of a request that expires undecided.
    #[must_use]
    pub fn with_charge(mut self, charge: Option<&crate::directorates::m::charges::Charge>) -> Self {
        if let Some(charge) = charge {
            self.green_ink.re_asks_on_expiry = charge.settings.default_on_expiry
                == crate::directorates::registry::approvals::OnExpiry::ReAsk;
        }
        self
    }

    /// Normalizes `operation` for policy judgement.
    #[must_use]
    pub fn of(operation: &crate::directorates::m::roster::Operation) -> Self {
        Self {
            issues: operation.issues.clone(),
            green_ink: GreenInkKeys::of(&operation.green_ink),
            harness: HarnessKeys::of(&operation.harness),
            vetting: VettingKeys::of(&operation.vetting),
            quarantine: QuarantineKeys::of(&operation.quarantine),
        }
    }
}

/// Bundle limits for script provider libraries (`plugin_scan.bundle_limits`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct PluginScanBundleLimits {
    /// Maximum manifest size in bytes.
    #[builder(rank = "descending")]
    pub manifest_bytes: u64,
    /// Maximum total bytes across bundle files.
    #[builder(rank = "descending")]
    pub total_bytes: u64,
    /// Maximum file and directory count in a bundle.
    #[builder(rank = "descending")]
    pub files: u32,
    /// Maximum directory depth under the manifest.
    #[builder(rank = "descending")]
    pub depth: u32,
    /// Maximum `paths` entries in a manifest.
    #[builder(rank = "descending")]
    pub paths: u32,
}

impl Default for PluginScanBundleLimits {
    fn default() -> Self {
        Self {
            manifest_bytes: 1 << 20,
            total_bytes: 512 << 20,
            files: 10_000,
            depth: 8,
            paths: 64,
        }
    }
}

/// The keys of a `plugin_scan` subject a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct PluginScanKeys {
    /// Whether plugin checking is disabled (`PluginProfile::Off`).
    #[map(default)]
    pub profile_off: bool,
    /// A library is unpinned while a pin set is present.
    #[map(default)]
    pub unpinned_with_pin_set: bool,
    /// A library is unpinned and no pin set is present.
    #[map(default)]
    pub unpinned_without_pin_set: bool,
    /// A library digest or signature does not match its pin entry.
    #[map(default)]
    pub pin_mismatch: bool,
    /// A library is pinned by MD5.
    #[map(default)]
    pub md5_pin: bool,
    /// A library is pinned by SHA-1.
    #[map(default)]
    pub sha1_pin: bool,
    /// A library is admitted by publisher signature alone.
    #[map(default)]
    pub publisher_signature_only: bool,
    /// A script library is granted reach to other providers.
    #[map(default)]
    pub reaches_other_providers: bool,
    /// An `ai6_account_provider` script library runs in a non-sandboxed interpreter.
    #[map(default)]
    pub unsandboxed_account_provider: bool,
    /// Source settings specify custom module search `paths`.
    #[map(default)]
    pub source_paths: bool,
    /// Source settings specify a custom `home`.
    #[map(default)]
    pub source_home: bool,
    /// Source settings override another declared setting from its default.
    #[map(default)]
    pub source_other_setting: bool,
    /// A shared interpreter widens a script library's reach.
    #[map(default)]
    pub shared_interpreter_reach_widened: bool,
    /// Script bundle scan limits.
    #[map(default)]
    pub bundle_limits: PluginScanBundleLimits,
}

impl PluginScanKeys {
    /// Takes what `other` found: a flag is set when either set it. The bundle limits stay as they
    /// are, since both come from the one policy.
    #[cfg_attr(not(feature = "host-providers"), allow(dead_code))]
    pub(crate) fn absorb(&mut self, other: &Self) {
        self.profile_off |= other.profile_off;
        self.unpinned_with_pin_set |= other.unpinned_with_pin_set;
        self.unpinned_without_pin_set |= other.unpinned_without_pin_set;
        self.pin_mismatch |= other.pin_mismatch;
        self.md5_pin |= other.md5_pin;
        self.sha1_pin |= other.sha1_pin;
        self.publisher_signature_only |= other.publisher_signature_only;
        self.reaches_other_providers |= other.reaches_other_providers;
        self.unsandboxed_account_provider |= other.unsandboxed_account_provider;
        self.source_paths |= other.source_paths;
        self.source_home |= other.source_home;
        self.source_other_setting |= other.source_other_setting;
        self.shared_interpreter_reach_widened |= other.shared_interpreter_reach_widened;
    }
}

/// The judged keys of `provider:agent/acp`.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct AcpSettingsKeys {
    /// Whether `desk` Runs start with the agent's own tools.
    #[map(default)]
    pub unconfined_desk: bool,
    /// Whether remote Theater Runs assume client-only fs/terminal tools.
    #[map(default)]
    pub client_tools: bool,
}

/// The judged keys of `provider:agent/antigravity`.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct AntigravitySettingsKeys {
    /// Permission rules added by `allowed_tools` (excluding denied rules).
    #[map(default)]
    pub allowed_tools: Vec<String>,
}

impl AntigravitySettingsKeys {
    /// Reads raw `handler_settings` and removes rules that `denied_tools` also names.
    pub(crate) fn from_value(value: &Value) -> Result<Self, String> {
        let (allowed, denied) = read_tool_lists(value)?;
        Ok(Self {
            allowed_tools: allowed
                .into_iter()
                .filter(|rule| !denied.contains(rule))
                .collect(),
        })
    }
}

/// The judged keys of `provider:agent/claude`.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct ClaudeSettingsKeys {
    /// Permission rules added by `allowed_tools` (excluding denied rules).
    #[map(default)]
    pub allowed_tools: Vec<String>,
    /// Whether the Claude hook listener plugin is enabled.
    #[map(default)]
    pub hook_plugin: bool,
}

impl ClaudeSettingsKeys {
    /// Reads raw `handler_settings` and removes rules that `denied_tools` also names.
    pub(crate) fn from_value(value: &Value) -> Result<Self, String> {
        let (allowed, denied) = read_tool_lists(value)?;
        let hook_plugin = TryAsRef::<guatiao::Map>::try_as_ref(value)
            .and_then(|map| map.get("hook_plugin"))
            .map(bool::from_value)
            .transpose()
            .map_err(|error| error.to_string())?
            .unwrap_or(false);
        Ok(Self {
            allowed_tools: allowed
                .into_iter()
                .filter(|rule| !denied.contains(rule))
                .collect(),
            hook_plugin,
        })
    }
}

/// The variable of an Agent's environment the Codex handler reads its tool check from.
pub const CODEX_TOOL_CHECK_ENV: &str = "AI6_CODEX_TOOL_CHECK";

fn strict_tool_check() -> String {
    "strict".to_owned()
}

fn refuse_escalation() -> String {
    "refuse".to_owned()
}

/// The kinds of allowance the Codex handler reads as an account's limits unless told otherwise.
fn default_limit_kinds() -> Vec<String> {
    ["usage_quota", "rate_limit", "credit", "context_window"]
        .map(str::to_owned)
        .to_vec()
}

/// The judged keys of `provider:agent/codex`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct CodexSettingsKeys {
    /// What Codex does when a tool outside the Run's configured MCP servers is found, from
    /// `AI6_CODEX_TOOL_CHECK` in the Agent's environment: `strict` (the default, also when it is
    /// unset) holds the thread back; `warn` starts it all the same.
    #[map(default = strict_tool_check())]
    pub tool_check: String,
    /// What the handler answers a command or file change approval request of a Run whose
    /// loadout sets a sandbox, from `escalation_under_sandbox` in the route's `handler_settings`
    /// or the Station's `[providers.codex]`: `refuse` (the default, also when it is unset)
    /// declines it; `allow` asks green ink, and what it approves runs outside the sandbox.
    #[map(default = refuse_escalation())]
    pub escalation_under_sandbox: String,
    /// The kinds of allowance whose exhaustion limits the account, from `limit_kinds` in the
    /// route's `handler_settings` or the Station's `[providers.codex]`: `usage_quota`, `rate_limit`,
    /// `credit` and `context_window` by default (also when it is unset).
    #[map(default = default_limit_kinds())]
    pub limit_kinds: Vec<String>,
}

impl Default for CodexSettingsKeys {
    fn default() -> Self {
        Self {
            tool_check: strict_tool_check(),
            escalation_under_sandbox: refuse_escalation(),
            limit_kinds: default_limit_kinds(),
        }
    }
}

impl CodexSettingsKeys {
    /// Reads the tool check of an Agent's environment, the way the handler does: without case.
    #[must_use]
    pub fn of_env(env: &std::collections::BTreeMap<String, String>) -> Self {
        Self {
            tool_check: env
                .get(CODEX_TOOL_CHECK_ENV)
                .map_or_else(strict_tool_check, |value| value.trim().to_ascii_lowercase()),
            escalation_under_sandbox: refuse_escalation(),
            limit_kinds: default_limit_kinds(),
        }
    }

    /// The same with `escalation_under_sandbox` read from the route's merged settings table.
    ///
    /// # Errors
    ///
    /// A sentence when the setting is not text.
    pub fn of_settings(
        env: &std::collections::BTreeMap<String, String>,
        table: &std::collections::BTreeMap<String, Value>,
    ) -> Result<Self, String> {
        let mut keys = Self::of_env(env);
        if let Some(value) = table.get("escalation_under_sandbox") {
            keys.escalation_under_sandbox =
                String::from_value(value).map_err(|error| error.to_string())?;
        }
        if let Some(value) = table.get("limit_kinds") {
            keys.limit_kinds =
                <Vec<String>>::from_value(value).map_err(|error| error.to_string())?;
        }
        Ok(keys)
    }
}

fn read_tool_lists(value: &Value) -> Result<(Vec<String>, Vec<String>), String> {
    let Some(map) = TryAsRef::<guatiao::Map>::try_as_ref(value) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let read = |key: &str| -> Result<Vec<String>, String> {
        map.get(key)
            .map(<Vec<String>>::from_value)
            .transpose()
            .map_err(|error| error.to_string())
            .map(Option::unwrap_or_default)
    };
    Ok((read("allowed_tools")?, read("denied_tools")?))
}

/// A table of settings of a handler AI6 describes nothing of, described by what it holds: each key
/// as the kind of value it is (a flag, a whole number, a number, a text or a list of texts), with
/// the keys of any other kind left out, and the table itself with them.
pub(crate) fn described_by_value(value: &Value) -> (coqui_builder::Description, Value) {
    use coqui_builder::Description;
    use coqui_builder::describe::Field;

    let mut fields = Vec::new();
    let mut kept = guatiao::Map::new();
    if let Some(map) = TryAsRef::<guatiao::Map>::try_as_ref(value) {
        for entry in map.iter() {
            let held = entry.value();
            let description = if bool::from_value(held).is_ok() {
                Description::leaf::<bool>()
            } else if i64::from_value(held).is_ok() {
                Description::leaf::<i64>()
            } else if f64::from_value(held).is_ok() {
                Description::leaf::<f64>()
            } else if String::from_value(held).is_ok() {
                Description::leaf::<String>()
            } else if <Vec<String>>::from_value(held).is_ok() {
                Description::list(Description::leaf::<String>())
            } else {
                continue;
            };
            fields.push(Field::new(entry.key(), description));
            kept.set(entry.key(), held.clone());
        }
    }
    (Description::group(fields), kept.into())
}
