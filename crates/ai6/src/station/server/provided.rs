//! Pool accounts of a kind an account provider defines: what the Station resolves one to, how its credential
//! reaches the harness that takes it, and how its plan usage is read.
//!
//! The provider, not AI6, says what the kind is: its settings (a property marked `x-sensitive` is a credential), the
//! standards it provides and the address it talks to. The harness decides how an account of a standard it accepts
//! is applied (a variable, or a login saved to a home). Nothing here names a kind.

use std::collections::BTreeMap;
use std::sync::Arc;

use ai6_api::account::{AccountHost, AccountHostContext, Ai6AccountProvider};
use coqui_acp_api::guatiao::library::Object;
use coqui_acp_api::{AccountGrant, AccountKindInfo, AccountRef, Credentials};
use guatiao::{Map, TryAsRef};

use crate::bounds::Limit;
use crate::directorates::m::provider_secrets::{NOWHERE, SecretBearing};
use crate::directorates::q::GATEWAY_KIND;
use crate::directorates::q::harness_accounts::{self, Applying};
use crate::directorates::q::{
    Account, AccountPool, Loadout, SecretBroker, SecretLease, SecretLeaseRequest,
    is_default_provider,
};
use crate::provider_settings::ChosenSettings;
use crate::providers::{check_kind_schema, credential_keys};

use super::DaemonState;
use crate::station::account_host::{
    FetchLimits, HostAudit, HostHandle, StationAccountHost, account_addresses,
};

/// Where the value of one credential comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Source {
    /// The loadout secret of this name, leased for the Run (or the read) and revoked after it.
    Secret(String),
    /// A value written in the account's record, which the pool allowed.
    Inline,
    /// The sign-in the account's provider made, sealed in the Registry and opened when a Run or a read asks.
    SignIn(super::sign_in::Sealed),
}

/// A provided account, as this Station reads it: its provider, the kind the provider offers, what the account
/// provides, and where each of its credentials comes from.
pub(super) struct Resolved {
    pub(super) provider: Box<dyn Ai6AccountProvider>,
    pub(super) info: AccountKindInfo,
    /// The standards the account provides, as the provider reads them from its settings.
    pub(super) provides: Vec<String>,
    /// Each credential by its key.
    pub(super) sources: BTreeMap<String, Source>,
    /// The settings the provider is asked with: the account's, without its credentials.
    pub(super) settings: ChosenSettings,
    /// Whether the provider is a script's: it is handed no credential, and reaches one only through the host.
    pub(super) scripted: bool,
}

/// The ID a grant of `account` in `pool` carries.
fn id_of(pool: &AccountPool, account: &Account) -> String {
    format!("{}/{}", pool.id(), account.name())
}

/// Reads `account` of `pool` against the account provider that keeps its kind, as this Station has loaded it.
///
/// # Errors
///
/// Why the account is not one this Station can use: the provider is not loaded or does not offer the kind, a setting
/// is not the kind's, a credential is written in the record where the pool does not allow it, or the account names no
/// secret for a credential. The text names the account, the provider and the key, never a value.
pub(super) fn resolve(
    state: &DaemonState,
    pool: &AccountPool,
    account: &Account,
) -> Result<Resolved, String> {
    let name = id_of(pool, account);
    let provided = account
        .provided()
        .ok_or_else(|| format!("account {name} is of a kind the harness keeps"))?;
    let provider = state
        .plugins
        .account_provider(provided.provider_id(), None)
        .map_err(|error| {
            format!(
                "account {name}: the account provider {:?} is not available on this Station: {error}",
                provided.provider_id()
            )
        })?;
    let offer = provider
        .offers()
        .map_err(|error| format!("account {name}: {}", error.message()))?;
    let info = offer.kind(provided.kind_id()).cloned().ok_or_else(|| {
        let offered: Vec<&str> = offer.kinds.iter().map(|kind| kind.id.as_str()).collect();
        format!(
            "account {name}: provider {:?} offers no kind {:?} (it offers {})",
            provided.provider_id(),
            provided.kind_id(),
            offered.join(", ")
        )
    })?;
    let keys = credential_keys(&info.settings);
    if let Some(key) = provided
        .credential_secrets()
        .keys()
        .find(|key| !keys.contains(key))
    {
        return Err(format!(
            "account {name}: {key:?} is no credential of kind {:?} of provider {:?} (it takes {})",
            provided.kind_id(),
            provided.provider_id(),
            if keys.is_empty() {
                "none".to_owned()
            } else {
                keys.join(", ")
            }
        ));
    }
    let mut sources = BTreeMap::new();
    let mut settings = ChosenSettings::new();
    let signs_in =
        provided.credentials_source() == crate::directorates::q::CredentialsSource::SignIn;
    for (key, value) in provided.chosen_settings().iter() {
        if !keys.iter().any(|credential| credential == key) {
            settings.insert(key, value.clone());
            continue;
        }
        if signs_in {
            return Err(format!(
                "account {name}: {key:?} is a credential, and the account takes its credentials from the provider's sign-in: leave it out of `settings`"
            ));
        }
        if !pool.allows_inline_credentials() {
            return Err(format!(
                "account {name}: {key:?} is a credential and holds a value written in the record: name a secret as {{ secret = \"<name>\" }}, or turn allow_inline_credentials on for pool {:?}",
                pool.id()
            ));
        }
        if provided.chosen_settings().get_str(key)
            == Some(crate::directorates::m::provider_secrets::REDACTED)
        {
            return Err(format!(
                "account {name}: {key:?} is a credential and holds the placeholder a read shows in its place, not a value"
            ));
        }
        if provided.chosen_settings().get_str(key).is_none() {
            return Err(format!(
                "account {name}: {key:?} is a credential written as something that is not a value or a secret name, which this Station does not read"
            ));
        }
        sources.insert(key.to_owned(), Source::Inline);
    }
    for (key, secret) in provided.credential_secrets() {
        sources.insert(key.clone(), Source::Secret(secret.clone()));
    }
    if signs_in {
        let sealed = super::sign_in::Sealed::of(state, pool, account)?;
        let held = sealed.keys()?.unwrap_or_else(|| keys.clone());
        for key in held.into_iter().filter(|key| keys.contains(key)) {
            sources.insert(key, Source::SignIn(sealed.clone()));
        }
    }
    // A kind with one credential and none named reads the account's `secret`, else the secret named like it.
    if sources.is_empty()
        && let [key] = keys.as_slice()
        && let Some(secret) = account.secret_name()
    {
        sources.insert(key.clone(), Source::Secret(secret.to_owned()));
    }
    check_kind_schema(
        &format!("account {name}.settings"),
        provided.provider_id(),
        provided.kind_id(),
        &info.settings,
        &settings,
        false,
    )?;
    let trusted_defaults = is_default_provider(provided.provider_id());
    let policy = state.config.effective_policy();
    for address in account_addresses(&info, &settings, trusted_defaults) {
        policy
            .judge_address_login(&address)
            .map_err(|why| format!("account {name}: {why}"))?;
    }
    let provides = provider
        .provides(AccountRef::new(&name, provided.kind_id()).settings(settings.value().clone()))
        .map_err(|error| format!("account {name}: {}", error.message()))?;
    let scripted = state.plugins.is_script(provided.provider_id());
    Ok(Resolved {
        provider,
        info,
        provides,
        sources,
        settings,
        scripted,
    })
}

impl Resolved {
    /// The credential keys the account holds.
    fn held(&self) -> Vec<&str> {
        self.sources.keys().map(String::as_str).collect()
    }

    /// How the harness `handler` runs takes the account.
    ///
    /// # Errors
    ///
    /// That the handler does not take the standards the account provides, naming both lists.
    pub(super) fn applying(&self, handler: &str) -> Result<Applying, String> {
        let standards = coqui_acp_api::AccountStandards::new(&self.info);
        let settings = TryAsRef::<Map>::try_as_ref(self.settings.value());
        let keys = credential_keys(&self.info.settings);
        let applying = harness_accounts::applying_by(
            handler,
            &self.provides,
            &self.held(),
            &keys,
            &|standard| standards.applied_as(settings, standard),
        )?;
        // A gateway's key is an API key: it fills no harness's own login.
        if self.info.id == GATEWAY_KIND && !harness_accounts::is_api_standard(applying.standard()) {
            return Err(format!(
                "handler {handler:?} takes this {GATEWAY_KIND} account as {:?}, a harness login, which no gateway key fills: an {GATEWAY_KIND} account provides API standards (`anthropic-api`, `openai-api`)",
                applying.standard()
            ));
        }
        Ok(applying)
    }

    /// The grant of the account with no credential, and every setting it has: what its provider is asked with.
    fn grant(&self, id: String, kind: &str) -> AccountGrant {
        AccountGrant::new(id, kind)
            .provides(self.provides.clone())
            .settings(self.settings.value().clone())
    }

    /// The grant a harness is given: the address it takes the account at and no other setting, since the harness
    /// reads the settings of the standard it takes the account as and nothing else of the kind's. The address is the
    /// one the kind names for that standard (`applying`), else the account's `base_url`.
    fn harness_grant(&self, id: String, kind: &str, applying: &Applying) -> AccountGrant {
        let mut only = ChosenSettings::new();
        if let Some(url) = applying.base_url() {
            only.insert("base_url", url);
        } else if let Some(url) = self.settings.get("base_url") {
            only.insert("base_url", url.clone());
        }
        AccountGrant::new(id, kind)
            .provides(self.provides.clone())
            .settings(only.value().clone())
    }

    /// Why the account's plan usage is not read, when the kind talks to an address that has no default and the
    /// account names none: a credential is sent only to the address the account's Runs use.
    fn missing_endpoint(&self) -> Option<String> {
        self.info
            .endpoints
            .iter()
            .filter(|endpoint| endpoint.default.is_none())
            .find_map(|endpoint| endpoint.key.as_deref())
            .filter(|key| !self.settings.contains_key(key))
            .map(|key| {
                format!(
                    "no endpoint: the account names no {key}, and a credential is sent only to the address its Runs use"
                )
            })
    }
}

/// Adds `setting = "<value>"` to the configuration of the Codex home `home`.
pub(super) fn set_in_home(
    home: &std::path::Path,
    setting: &str,
    value: &str,
) -> Result<(), String> {
    let file = home.join("config.toml");
    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let quoted = serde_json::to_string(value).map_err(|error| error.to_string())?;
    text.push_str(&format!("{setting} = {quoted}\n"));
    std::fs::write(&file, text).map_err(|error| format!("{}: {error}", file.display()))
}

/// Runs `use_value` on the value of the credential `key`, leased from `lease` when it is a secret.
fn with_value<T>(
    account: &Account,
    source: &Source,
    key: &str,
    lease: Option<&SecretLease>,
    use_value: impl FnOnce(&str) -> T,
) -> Result<T, String> {
    match source {
        Source::Secret(secret) => lease
            .ok_or_else(|| "the credential was not leased".to_owned())?
            .expose(secret, use_value)
            .map_err(|error| error.to_string()),
        Source::Inline => account
            .provided()
            .and_then(|provided| provided.chosen_settings().get_str(key))
            .map(use_value)
            .ok_or_else(|| format!("{key:?} holds no value")),
        Source::SignIn(sealed) => sealed.expose(key, use_value),
    }
}

/// Leases the secrets of `names` for `mission_id`.
fn lease(
    state: &DaemonState,
    broker: &SecretBroker,
    pool: &AccountPool,
    account: &Account,
    mission_id: &str,
    names: Vec<String>,
) -> Result<Option<SecretLease>, String> {
    if names.is_empty() {
        return Ok(None);
    }
    let name = id_of(pool, account);
    let loadout = Loadout::for_secrets(pool, account, names);
    let request = SecretLeaseRequest::with_ttl(
        state.station_id.clone(),
        mission_id,
        state.station.limits().secrets.lease_ttl.0,
    )
    .map_err(|error| error.to_string())?;
    broker
        .lease(&loadout, request)
        .map(Some)
        .map_err(|error| format!("account {name}'s credential could not be leased: {error}"))
}

/// Puts the credential of `account`, an account of a kind a provider defines, where the harness of `pool` reads it.
///
/// The harness is given the one credential its slot of the accepted standard takes, with the account's settings
/// (its `base_url` among them) and no other credential. A slot that is a variable sets it; a login saved to a home
/// is logged in to a `CODEX_HOME` the Station makes for the Mission. An account that names its own `env` variable
/// is set there by AI6 alone.
pub(super) fn hand_over(
    state: &DaemonState,
    broker: &SecretBroker,
    pool: &AccountPool,
    account: &Account,
    mission_id: &str,
    site: super::accounts::Site,
    environment: &mut BTreeMap<String, String>,
) -> Result<Option<SecretLease>, String> {
    let name = id_of(pool, account);
    let resolved = resolve(state, pool, account)?;
    let applying = resolved
        .applying(pool.handler())
        .map_err(|error| format!("account {name}: {error}"))?;
    let provided = account
        .provided()
        .ok_or_else(|| format!("account {name} is of a kind the harness keeps"))?;
    // A credential is sent only to the address the account names: a kind with no default address that names none is
    // not handed over.
    if let Some(why) = resolved.missing_endpoint() {
        return Err(format!("account {name}: {why}"));
    }
    let logs_in = applying.logs_in_to_a_home();
    if logs_in && !site.on_station {
        return Err(format!(
            "account {name} is logged in to a CODEX_HOME on the Station, so its harness must run on the Station's own host"
        ));
    }
    // The key the account holds the credential under, and the key the harness is given it under: the same, unless
    // the account's kind gives its key another name for the standard.
    let held = applying.held_key();
    let key = applying.credential();
    let source = resolved
        .sources
        .get(held)
        .ok_or_else(|| format!("account {name} holds no credential {held:?}"))?;
    let leased = lease(
        state,
        broker,
        pool,
        account,
        mission_id,
        match source {
            Source::Secret(secret) => vec![secret.clone()],
            Source::Inline | Source::SignIn(_) => Vec::new(),
        },
    )?;
    let grant = resolved.harness_grant(name.clone(), provided.kind_id(), &applying);
    let handed = with_value(account, source, held, leased.as_ref(), |value| {
        if logs_in {
            let home = super::accounts::home_for(state, mission_id, pool, account)?;
            state
                .station
                .credentials
                .accounts
                .login(state.station.limits().accounts.login_timeout.0)
                .login(pool, account, &grant, Some(key), &home, value)
                .map_err(|error| format!("account {name} was not logged in: {error}"))?;
            // Codex reads its endpoint from the home's configuration, which the login does not write.
            if let (Some(setting), Some(url)) = (
                applying.base_url_setting(),
                applying
                    .base_url()
                    .or_else(|| resolved.settings.get_str("base_url")),
            ) {
                set_in_home(&home, setting, url)
                    .map_err(|error| format!("account {name}: {error}"))?;
            }
            harness_accounts::apply_directory(
                applying.harness().handler(),
                pool.id(),
                account.name(),
                &home,
                environment,
            )
            .map_err(|error| format!("account {name}: {error}"))?;
            harness_accounts::strip_endpoints(environment);
            return Ok(());
        }
        let credentials: Credentials = [(key, value)].into_iter().collect();
        harness_accounts::apply_provided(
            applying.harness(),
            &grant.clone().credentials(credentials),
            environment,
        )
        .map_err(|error| format!("account {name}: {error}"))
    })
    .and_then(|applied| applied);
    match handed {
        Ok(()) => Ok(leased),
        Err(error) => {
            if let Some(leased) = leased {
                let _ = leased.revoke();
            }
            Err(error)
        }
    }
}

/// The credential the harness of `pool` is given of `account`, for the masks of a Run that holds it already; `read`
/// answers a secret a loadout declares. `None` when it cannot be told or read.
pub(super) fn held_value(
    state: &DaemonState,
    pool: &AccountPool,
    account: &Account,
    read: &dyn Fn(&Loadout, &str) -> Option<String>,
) -> Option<String> {
    let resolved = resolve(state, pool, account).ok()?;
    let applying = resolved.applying(pool.handler()).ok()?;
    let held = applying.held_key();
    match resolved.sources.get(held)? {
        Source::Secret(secret) => {
            let loadout = Loadout::for_secrets(pool, account, vec![secret.clone()]);
            read(&loadout, secret)
        }
        source => with_value(account, source, held, None, str::to_owned).ok(),
    }
}

/// The plan usage of `account`, read by the account provider that keeps its kind with every credential it holds and
/// its settings: a request to the account's own address, no program started and no model turn. The credentials are
/// leased for the read alone.
///
/// An account whose kind talks to an address with no default, and which names none, reports that it is not read, and
/// no request is made.
///
/// # Errors
///
/// Why the account could not be resolved or leased, or the provider's refusal, which names no credential.
#[cfg(test)]
pub(super) fn usage(
    state: &DaemonState,
    broker: &SecretBroker,
    pool: &AccountPool,
    account: &Account,
    holder: &str,
    operation: Option<&str>,
) -> Result<coqui_acp_api::UsageReport, String> {
    usage_or_refusal(state, broker, pool, account, holder, operation).map_err(|failed| failed.why)
}

/// The plan limits of a provided account, saying whether a failure is the service refusing its login.
pub(super) fn usage_or_refusal(
    state: &DaemonState,
    broker: &SecretBroker,
    pool: &AccountPool,
    account: &Account,
    holder: &str,
    operation: Option<&str>,
) -> Result<coqui_acp_api::UsageReport, harness_accounts::UsageFailure> {
    let name = id_of(pool, account);
    let resolved = resolve(state, pool, account)?;
    // Only an account the pool's harness takes is read.
    resolved
        .applying(pool.handler())
        .map_err(|error| format!("account {name}: {error}"))?;
    if let Some(why) = resolved.missing_endpoint() {
        return Ok(coqui_acp_api::UsageReport::unsupported(why));
    }
    let provided = account
        .provided()
        .ok_or_else(|| format!("account {name} is of a kind the harness keeps"))?;
    let mut names: Vec<String> = resolved
        .sources
        .values()
        .filter_map(|source| match source {
            Source::Secret(secret) => Some(secret.clone()),
            Source::Inline | Source::SignIn(_) => None,
        })
        .collect();
    names.sort();
    names.dedup();
    let leased = lease(state, broker, pool, account, holder, names)?.map(Arc::new);
    let mut credentials = Credentials::new();
    let mut granted = Vec::new();
    let mut failed = None;
    // A script's grant holds no credential: it reaches the account's secrets only through the host's audited lookup.
    for (key, source) in resolved.sources.iter().filter(|_| !resolved.scripted) {
        match with_value(account, source, key, leased.as_deref(), |value| {
            granted.push(value.to_owned());
            credentials.insert(key.clone(), value);
        }) {
            Ok(()) => {}
            Err(error) => {
                failed = Some(error);
                break;
            }
        }
    }
    let read = match failed {
        Some(error) => Err(harness_accounts::UsageFailure::unread(error)),
        None => {
            let grant = resolved
                .grant(name, provided.kind_id())
                .credentials(credentials);
            let (host, handle) =
                host_for(state, pool, account, &resolved, operation, leased.clone());
            let read = harness_accounts::read_through(resolved.provider.as_ref(), grant, host);
            handle.finish();
            read
        }
    };
    // What an error may not repeat: every value the call was granted or leased.
    let mut values = granted;
    if let Some(leased) = &leased {
        values.extend(leased_values(leased));
    }
    // The lease ends with the read: a provider's lookups of the account's secrets answer from it and no longer.
    if let Some(leased) = leased
        && let Err(error) = leased.revoke()
    {
        tracing::warn!("a credential lease for {holder} was not revoked: {error}");
    }
    let bytes = state.station.limits().accounts.error_bytes;
    read.map_err(|failed| harness_accounts::UsageFailure {
        why: scrub(&failed.why, &values, bytes),
        ..failed
    })
    .map(|report| scrub_report(report, &values))
}

/// `report` with every one of `values` removed from every string in it (the account, the reason, the sources, and each
/// bucket's id, label, group, models, unit, source and evidence): a provider's report is kept and shown, and it may echo
/// what it was given. A report that cannot be read back after the removal is replaced by one that says so.
pub(super) fn scrub_report(
    report: coqui_acp_api::UsageReport,
    values: &[String],
) -> coqui_acp_api::UsageReport {
    let Ok(mut text) = serde_json::to_string(&report) else {
        return coqui_acp_api::UsageReport::unsupported(
            "the provider's report could not be checked",
        );
    };
    for value in values.iter().filter(|value| !value.is_empty()) {
        text = text.replace(value.as_str(), "[removed]");
        // The text of a value as JSON writes it inside a string.
        if let Ok(escaped) = serde_json::to_string(value.as_str()) {
            text = text.replace(&escaped[1..escaped.len() - 1], "[removed]");
        }
    }
    serde_json::from_str(&text).unwrap_or_else(|_| {
        coqui_acp_api::UsageReport::unsupported(
            "the provider's report held a credential and was withheld",
        )
    })
}

/// The values of every secret of `lease`.
fn leased_values(lease: &SecretLease) -> Vec<String> {
    lease
        .names()
        .iter()
        .filter_map(|name| lease.expose(name, str::to_owned).ok())
        .collect()
}

/// `text` with every one of `values` replaced by `[removed]` and cut to `bytes` (`[accounts] error_bytes`): a provider's error is kept and
/// shown, and it may echo what it was given.
pub(super) fn scrub(text: &str, values: &[String], bytes: Limit) -> String {
    let mut clean = text.to_owned();
    for value in values.iter().filter(|value| !value.is_empty()) {
        clean = clean.replace(value.as_str(), "[removed]");
    }
    let bytes = bytes.or_max();
    if clean.len() > bytes {
        let mut end = bytes;
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean.truncate(end);
        clean.push_str("...");
    }
    clean
}

/// The addresses a provider's fetch may go to for `account`: the values of its settings the kind marks as an endpoint
/// (`endpoints[].key`) or as a `uri`, which the account's own record holds.
///
/// A kind's endpoint defaults are the provider's own words, so they count only for a native provider of a kind AI6
/// itself maps to it (`DEFAULT_PROVIDERS`): a script that declared a default of its own would otherwise choose where
/// the account's credential goes.
fn fetch_addresses(account: &Account, resolved: &Resolved) -> Vec<String> {
    let trusted = !resolved.scripted
        && account
            .provided()
            .is_some_and(|provided| is_default_provider(provided.provider_id()));
    account_addresses(&resolved.info, &resolved.settings, trusted)
}

/// The host lent to a provider for a read of `account` of `pool`, made for the Station (a plan usage read names no Run,
/// so its egress is the Station's own) and for `operation` when the read is made for one. It answers `secret` from
/// `lease`, with the account's own secrets and no other.
pub(super) fn host_for(
    state: &DaemonState,
    pool: &AccountPool,
    account: &Account,
    resolved: &Resolved,
    operation: Option<&str>,
    lease: Option<Arc<SecretLease>>,
) -> (Object<dyn AccountHost>, HostHandle) {
    let mut context = AccountHostContext::new(state.station_id.clone())
        .pool(pool.id())
        .account(id_of(pool, account));
    if let Some(operation) = operation {
        context = context.operation(operation);
    }
    let intake = state.intake.clone();
    let clock = state.clock.clone();
    let audit = HostAudit::new(
        state.station_id.clone(),
        move |record| intake.record_audit(record),
        move || clock.now() as f64,
    );
    let mut host = StationAccountHost::new(
        context,
        FetchLimits::from(&state.station.limits().accounts),
        audit,
    );
    host = host.origins(fetch_addresses(account, resolved));
    if let Some(lease) = lease {
        let credentials = resolved
            .sources
            .iter()
            .filter_map(|(key, source)| match source {
                Source::Secret(secret) => Some((key.clone(), secret.clone())),
                Source::Inline | Source::SignIn(_) => None,
            })
            .collect();
        host = host.secrets(lease, credentials);
    }
    host.lend()
}

/// What the pool view shows of `account`: its settings that name no credential (a value the kind marks as a
/// credential is never among them, whatever the record holds there; what else is hidden in one is `<redacted>`) and what
/// using its kind brings with it, as the provider says it. `None` for an account of a kind the harness keeps, and for one
/// whose provider is not loaded here.
pub(super) fn view(
    state: &DaemonState,
    account: &Account,
) -> Option<(ChosenSettings, Vec<String>)> {
    let provided = account.provided()?;
    let provider = state
        .plugins
        .account_provider(provided.provider_id(), None)
        .ok()?;
    let info = provider.offers().ok()?.kind(provided.kind_id()).cloned()?;
    let keys = credential_keys(&info.settings);
    let mut shown = TryAsRef::<Map>::try_as_ref(provided.chosen_settings().value())
        .cloned()
        .unwrap_or_default();
    hidden_in(&info.settings, |bearing| bearing.redact(&mut shown));
    let mut settings = ChosenSettings::new();
    for entry in shown.iter() {
        if !keys.iter().any(|credential| credential == entry.key()) {
            settings.insert(entry.key(), entry.value().clone());
        }
    }
    Some((settings, info.notices))
}

/// The facts about the secrets of `catalog`, with the settings of its providers as `plugins` have them described.
pub(super) fn secret_facts(
    plugins: &crate::station::plugins::Plugins,
    catalog: &crate::directorates::q::LoadoutCatalog,
    secrets_dir: Option<&std::path::Path>,
) -> crate::directorates::m::policies::facts::SecretFacts {
    crate::directorates::m::policies::facts::SecretFacts::described(catalog, secrets_dir, |id| {
        plugins.config_schema(id)
    })
}

/// The credentials written in the settings of `catalog`'s secret providers and of the providers that `roster` and
/// `theaters` chose, by what `plugins` have loaded.
pub(super) fn written_credential_facts(
    plugins: &crate::station::plugins::Plugins,
    catalog: Option<&crate::directorates::q::LoadoutCatalog>,
    (roster, theaters): (
        &crate::directorates::m::roster::Roster,
        &crate::directorates::m::theaters::Theaters,
    ),
) -> Vec<String> {
    use crate::directorates::m::policies::facts::RecordFacts;
    let schema_of = |id: &str| plugins.config_schema(id);
    let mut found = catalog.map_or_else(Vec::new, |catalog| {
        RecordFacts::written_in_secret_providers(catalog, schema_of)
    });
    found.extend(RecordFacts::written_in_records(
        roster,
        theaters,
        |kind, id| plugins.config_schema_of(kind, id),
    ));
    found
}

/// Runs `read` with what `schema`, a kind's settings schema, hides in an account's settings.
fn hidden_in<T>(schema: &guatiao::Value, read: impl FnOnce(SecretBearing<'_>) -> T) -> T {
    read(SecretBearing {
        schemas: &[schema],
        ..SecretBearing::default()
    })
}

/// Account names (`<pool>.<account>`) holding an inline credential in their provider settings, and each of their settings
/// that is hidden because its declaration leads nowhere (`<pool>.<account>.<setting>`, with why).
pub(super) fn inline_credential_facts(
    plugins: &crate::station::plugins::Plugins,
    catalog: Option<&crate::directorates::q::LoadoutCatalog>,
) -> Vec<String> {
    let Some(catalog) = catalog else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for pool in catalog.pools() {
        for account in pool.accounts() {
            let Some(provided) = account.provided() else {
                continue;
            };
            let Ok(provider) = plugins.account_provider(provided.provider_id(), None) else {
                continue;
            };
            let Some(info) = provider
                .offers()
                .ok()
                .and_then(|offer| offer.kind(provided.kind_id()).cloned())
            else {
                continue;
            };
            let keys = credential_keys(&info.settings);
            if keys
                .iter()
                .any(|key| provided.chosen_settings().contains_key(key))
            {
                found.push(format!("{}.{}", pool.id(), account.name()));
            }
            if let Some(table) = TryAsRef::<Map>::try_as_ref(provided.chosen_settings().value()) {
                let nowhere = hidden_in(&info.settings, |bearing| bearing.nowhere_paths(table));
                found.extend(nowhere.iter().map(|path| {
                    format!(
                        "{}.{}.{}{NOWHERE}",
                        pool.id(),
                        account.name(),
                        path.join(".")
                    )
                }));
            }
        }
    }
    found
}
