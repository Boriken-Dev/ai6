// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The host the Station lends an account provider for one call: where the call runs, an egress, and the secrets of
//! the account the call is for.
//!
//! A provider reaches only what this host lends. Every lookup it does not allow answers `GUATIAO_ERR_NOT_FOUND`,
//! refusal and absence alike, and is audited without the text the provider asked for (which may be a credential):
//!
//! - **`egress`** is the call's own place and no other, the Station's own client. `""` names it; any other id is
//!   refused. A request through it is `http` or `https` only, with a method of GET, HEAD, POST, PUT, PATCH, DELETE or
//!   OPTIONS, and goes only to the origins of the account's own address settings and its kind's endpoint defaults
//!   unless `station.accounts.host_fetch_origins` says `any`. The address a request connects to is checked as the
//!   connection is made, against link-local and cloud metadata addresses always, and against loopback and private
//!   ones unless it is the account's own origin; an IPv4-mapped address counts as its IPv4 address. A redirect is
//!   handed back and never followed, and bodies and time are bounded by `host_fetch_bytes` and `host_fetch_timeout`.
//! - **`secret`** answers a loadout secret the account's own record references, or the credential key of its kind
//!   that reads one (`api_key`), from the lease the call already holds. The audit record is written before the value
//!   is returned, and a failed audit refuses the lookup. No record holds a value.
//!
//! Each call is bounded: at most `host_secret_lookups` lookups and `host_fetches` requests (past them the answer is
//! busy), and `host_refusals_audited` refusals audited one by one, the rest counted in one
//! `account.host.refused.capped` record. When the call is over ([`HostHandle::finish`]) every lookup answers gone.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use ai6_api::account::{
    AccountHost, AccountHostContext, Egress, HttpHeader, HttpRequest, HttpResponse,
};
use guatiao::library::{Object, ProviderError};
use guatiao::{Secret, Status};
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::bounds::{Limit, TimeLimit};
use crate::directorates::q::SecretLease;
use crate::directorates::registry::store::AuditRecord;
use crate::directorates::section_00::denied::DenyList;
use crate::station::limits::{AccountLimits, FetchOrigins};

/// Writes one audit record.
type AuditWrite = dyn Fn(&AuditRecord) -> io::Result<()> + Send + Sync;

/// Where a provider's audit records are written, and the time they carry.
#[derive(Clone)]
pub struct HostAudit {
    station: String,
    write: Arc<AuditWrite>,
    now: Arc<dyn Fn() -> f64 + Send + Sync>,
}

impl HostAudit {
    /// An audit of the Station `station`, written by `write` and stamped by `now` (Unix seconds).
    pub fn new(
        station: impl Into<String>,
        write: impl Fn(&AuditRecord) -> io::Result<()> + Send + Sync + 'static,
        now: impl Fn() -> f64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            station: station.into(),
            write: Arc::new(write),
            now: Arc::new(now),
        }
    }
}

/// What one call may do through its host, from `[accounts]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchLimits {
    /// Bytes of a request's body and of an answer's; 0 turns fetches off.
    pub bytes: Limit,
    /// Time one request may take.
    pub timeout: TimeLimit,
    /// Requests one call may make.
    pub fetches: Limit,
    /// Secret lookups one call may make.
    pub secret_lookups: Limit,
    /// Refusals one call has audited one by one.
    pub refusals_audited: Limit,
    /// Where a request may go.
    pub origins: FetchOrigins,
}

impl From<&AccountLimits> for FetchLimits {
    fn from(limits: &AccountLimits) -> Self {
        Self {
            bytes: limits.host_fetch_bytes,
            timeout: limits.host_fetch_timeout,
            fetches: limits.host_fetches,
            secret_lookups: limits.host_secret_lookups,
            refusals_audited: limits.host_refusals_audited,
            origins: limits.host_fetch_origins,
        }
    }
}

/// The addresses a provider's fetch may go to for an account of the kind `info` with `settings`: the values of the
/// settings the kind marks as an endpoint (`endpoints[].key`) or as a `uri`, which the account's own record holds.
///
/// A kind's endpoint defaults are the provider's own words: they count only when `trusted_defaults` says the provider is
/// AI6's own choice for the kind, since a script that declared a default of its own would otherwise choose where the
/// account's credential goes.
#[must_use]
pub fn account_addresses(
    info: &coqui_acp_api::AccountKindInfo,
    settings: &crate::provider_settings::ChosenSettings,
    trusted_defaults: bool,
) -> Vec<String> {
    let mut keys: Vec<String> = info
        .endpoints
        .iter()
        .filter_map(|endpoint| endpoint.key.clone())
        .collect();
    keys.extend(crate::providers::uri_keys(&info.settings));
    keys.sort();
    keys.dedup();
    let mut addresses: Vec<String> = keys
        .iter()
        .filter_map(|key| settings.get_str(key).map(str::to_owned))
        .collect();
    if trusted_defaults {
        addresses.extend(
            info.endpoints
                .iter()
                .filter_map(|endpoint| endpoint.default.clone()),
        );
    }
    addresses
}

/// The scheme, host and port a request goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

impl Origin {
    /// The origin of `url`, when it is an `http` or `https` address with a host.
    #[must_use]
    pub fn of(url: &str) -> Option<Self> {
        let uri = Uri::try_from(url).ok()?;
        Self::of_uri(&uri)
    }

    fn of_uri(uri: &Uri) -> Option<Self> {
        let scheme = uri.scheme_str()?.to_ascii_lowercase();
        let default = match scheme.as_str() {
            "http" => 80,
            "https" => 443,
            _ => return None,
        };
        let host = bare(uri.host()?);
        (!host.is_empty()).then(|| Self {
            scheme,
            host,
            port: uri.port_u16().unwrap_or(default),
        })
    }
}

/// `host` in lowercase, an IPv6 literal without its brackets.
fn bare(host: &str) -> String {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase()
}

/// The addresses no fetch reaches, whoever asks: link-local and the cloud metadata services, those the web policy
/// of a Run names and the ones other clouds use.
const ALWAYS_DENIED: [&str; 9] = [
    "link-local",
    "metadata",
    "100.100.100.200",
    "192.0.0.192",
    "168.63.129.16",
    "fd20:ce::254",
    "0.0.0.0/8",
    // The NAT64 forms (64:ff9b::/96) of 169.254.0.0/16, 169.254.169.254 and 0.0.0.0/8.
    "64:ff9b::a9fe:0/112",
    "64:ff9b::/104",
];

/// What a fetch to anything but the account's own origin may not reach either: this machine and private networks.
const DENIED_BEYOND_THE_ACCOUNT: [&str; 2] = ["loopback", "private"];

/// Checks each address a request is about to connect to, as it is resolved, so the address checked is the address
/// used.
#[derive(Debug)]
struct Guarded {
    always: DenyList,
    beyond: DenyList,
    /// The hosts and ports of the account's own origins, which may be on this machine or a private network.
    own: Vec<(String, u16)>,
}

impl Guarded {
    fn new(own: &[Origin]) -> Self {
        let always = DenyList::parse(&ALWAYS_DENIED).expect("the always-denied entries are valid");
        let beyond = DenyList::parse(
            &ALWAYS_DENIED
                .iter()
                .chain(&DENIED_BEYOND_THE_ACCOUNT)
                .collect::<Vec<_>>(),
        )
        .expect("the denied entries are valid");
        Self {
            always,
            beyond,
            own: own
                .iter()
                .map(|origin| (origin.host.clone(), origin.port))
                .collect(),
        }
    }

    /// Whether `ip` may be connected to for the request to `host`:`port`.
    fn allows(&self, host: &str, port: u16, ip: IpAddr) -> bool {
        if self.always.denies_address(ip) {
            return false;
        }
        let exempt = self.own.iter().any(|(own, p)| own == host && *p == port);
        exempt || !self.beyond.denies_address(ip)
    }
}

impl Resolver for Guarded {
    fn resolve(
        &self,
        uri: &Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = DefaultResolver::default().resolve(uri, config, timeout)?;
        let (host, port) = Origin::of_uri(uri).map_or_else(
            || (bare(uri.host().unwrap_or_default()), 0),
            |origin| (origin.host, origin.port),
        );
        let mut kept = self.empty();
        for address in found.iter() {
            if self.allows(&host, port, address.ip()) {
                kept.push(*address);
            }
        }
        if kept.is_empty() {
            Err(ureq::Error::Io(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the address is not one a provider's fetch may reach",
            )))
        } else {
            Ok(kept)
        }
    }
}

/// The secrets a call may read: the lease the call holds, and the credential key each reads.
struct Lent {
    lease: Arc<SecretLease>,
    /// Credential key to the loadout secret it reads.
    credentials: BTreeMap<String, String>,
    /// The loadout secrets the account's record references.
    names: BTreeSet<String>,
}

impl Lent {
    /// The loadout secret `asked` names for this account: the secret itself, or the secret a credential key reads.
    fn resolve(&self, asked: &str) -> Option<&str> {
        self.names
            .get(asked)
            .or_else(|| self.credentials.get(asked))
            .map(String::as_str)
    }

    /// Whether `text` is, or holds, the value of a secret of the lease.
    fn holds_value(&self, text: &str) -> bool {
        self.lease.names().iter().any(|name| {
            self.lease
                .expose(name, |value| !value.is_empty() && text.contains(value))
                .unwrap_or(false)
        })
    }
}

/// What a call has done so far.
#[derive(Default)]
struct Counters {
    lookups: u64,
    fetches: u64,
    refusals: u64,
    audited_secrets: BTreeSet<String>,
    done: bool,
    capped_written: bool,
}

/// Everything the objects lent for one call share.
struct Shared {
    context: AccountHostContext,
    secrets: Option<Lent>,
    allowed: Vec<Origin>,
    limits: FetchLimits,
    audit: HostAudit,
    counters: Mutex<Counters>,
}

impl Shared {
    fn counters(&self) -> MutexGuard<'_, Counters> {
        self.counters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The counters of a call that is not over; a call that is over answers gone.
    fn open(&self) -> Result<MutexGuard<'_, Counters>, ProviderError> {
        let counters = self.counters();
        if counters.done {
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_GONE,
                "the call this host was lent for is over",
            ));
        }
        Ok(counters)
    }

    /// Writes one audit record for a lookup `action` of `target`. A target that is, or holds, a value the call leased is
    /// replaced: no record holds one.
    fn audit(&self, action: &str, target: &str) -> io::Result<()> {
        let audit = &self.audit;
        let target = if self
            .secrets
            .as_ref()
            .is_some_and(|lent| lent.holds_value(target))
        {
            "(withheld)".to_owned()
        } else {
            storable(target)
        };
        let record = AuditRecord {
            id: format!(
                "{}-{}",
                action.replace('.', "-"),
                uuid::Uuid::new_v4().simple()
            ),
            actor: audit.station.clone(),
            action: action.to_owned(),
            operation: self.context.operation.clone().unwrap_or_default(),
            resource: Some(match &self.context.pool {
                Some(pool) => format!("pool:{pool}"),
                None => format!("station:{}", audit.station),
            }),
            target,
            at: (audit.now)(),
        };
        (audit.write)(&record)
    }

    /// Counts a refused lookup and audits it one by one while the call's cap allows. `target` is never what the
    /// provider asked for.
    fn refused(&self, counters: &mut Counters, action: &str, target: &str) {
        counters.refusals += 1;
        if self.limits.refusals_audited.allows(counters.refusals)
            && let Err(error) = self.audit(action, target)
        {
            tracing::error!(%error, "audit record {action} was not written");
        }
    }

    /// Ends the call's lookups, and counts the refusals that were not audited one by one in one record.
    fn finish(&self) {
        let mut counters = self.counters();
        counters.done = true;
        let audited = self.limits.refusals_audited.get().unwrap_or(u64::MAX);
        if counters.refusals > audited && !counters.capped_written {
            counters.capped_written = true;
            let text = format!(
                "{} refusals, {audited} audited one by one",
                counters.refusals
            );
            if let Err(error) = self.audit("account.host.refused.capped", &text) {
                tracing::error!(%error, "audit record account.host.refused.capped was not written");
            }
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.finish();
    }
}

/// `text` as an audit record's target: no control character, at most 200 bytes, never empty.
fn storable(text: &str) -> String {
    let mut safe: String = text
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if safe.len() > 200 {
        let mut end = 200;
        while !safe.is_char_boundary(end) {
            end -= 1;
        }
        safe.truncate(end);
    }
    if safe.trim().is_empty() {
        "(blank)".to_owned()
    } else {
        safe
    }
}

fn not_found(what: &str) -> ProviderError {
    ProviderError::new(
        Status::GUATIAO_ERR_NOT_FOUND,
        &format!("this call is offered no {what}"),
    )
}

fn busy(what: &str) -> ProviderError {
    ProviderError::new(
        Status::GUATIAO_ERR_BUSY,
        &format!("this call has used up the {what} it may make"),
    )
}

fn bad(message: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, message)
}

/// The host of one account provider call, as the Station lends it, before it is lent.
pub struct StationAccountHost {
    context: AccountHostContext,
    secrets: Option<Lent>,
    allowed: Vec<Origin>,
    limits: FetchLimits,
    audit: HostAudit,
}

/// What the Station keeps of a host it lent, to end its call.
#[derive(Clone)]
pub struct HostHandle(Arc<Shared>);

impl HostHandle {
    /// Ends the call: every lookup after it answers gone, and the refusals that were not audited one by one are
    /// counted in one record.
    pub fn finish(&self) {
        self.0.finish();
    }
}

impl StationAccountHost {
    /// A host for a call made for the Station itself: `context` says where it runs, its egress is the Station's own,
    /// it reaches no origin and lends no secret until [`StationAccountHost::origins`] and
    /// [`StationAccountHost::secrets`] say which.
    pub fn new(context: AccountHostContext, limits: FetchLimits, audit: HostAudit) -> Self {
        Self {
            context,
            secrets: None,
            allowed: Vec::new(),
            limits,
            audit,
        }
    }

    /// The call's account has these addresses (its URL-valued settings and its kind's endpoint defaults): a request
    /// may go to their origins, and to those alone unless the settings say `any`.
    #[must_use]
    pub fn origins<S: AsRef<str>>(mut self, addresses: impl IntoIterator<Item = S>) -> Self {
        self.allowed = addresses
            .into_iter()
            .filter_map(|address| Origin::of(address.as_ref()))
            .collect();
        self
    }

    /// The call may read the secrets `credentials` names (each credential key of the account's kind to the loadout
    /// secret it reads), from `lease`, the lease the call holds for them.
    #[must_use]
    pub fn secrets(
        mut self,
        lease: Arc<SecretLease>,
        credentials: BTreeMap<String, String>,
    ) -> Self {
        self.secrets = Some(Lent {
            names: credentials.values().cloned().collect(),
            credentials,
            lease,
        });
        self
    }

    /// The host as the object a provider slot takes, and the handle that ends its call.
    #[must_use]
    pub fn lend(self) -> (Object<dyn AccountHost>, HostHandle) {
        let shared = Arc::new(Shared {
            context: self.context,
            secrets: self.secrets,
            allowed: self.allowed,
            limits: self.limits,
            audit: self.audit,
            counters: Mutex::new(Counters::default()),
        });
        (HostObject(shared.clone()).into_object(), HostHandle(shared))
    }

    /// The host as the object a provider slot takes, with no way to end its call before it is dropped.
    #[must_use]
    pub fn object(self) -> Object<dyn AccountHost> {
        self.lend().0
    }
}

struct HostObject(Arc<Shared>);

impl AccountHost for HostObject {
    fn context(&self) -> Result<AccountHostContext, ProviderError> {
        drop(self.0.open()?);
        Ok(self.0.context.clone())
    }

    fn egress(&self, id: &str) -> Result<Object<dyn Egress>, ProviderError> {
        let mut counters = self.0.open()?;
        let own = id.is_empty() || self.0.context.egress.as_deref() == Some(id);
        if !own {
            self.0.refused(
                &mut counters,
                "account.host.egress.refused",
                "(not this call's egress)",
            );
            return Err(not_found("egress"));
        }
        Ok(StationEgress(self.0.clone()).into_object())
    }

    fn secret(&self, name: &str) -> Result<Secret<String>, ProviderError> {
        let mut counters = self.0.open()?;
        counters.lookups += 1;
        if !self.0.limits.secret_lookups.allows(counters.lookups) {
            self.0.refused(
                &mut counters,
                "account.host.secret.refused",
                "(over the call's lookups)",
            );
            return Err(busy("secret lookups"));
        }
        let found = self
            .0
            .secrets
            .as_ref()
            .and_then(|lent| lent.resolve(name).map(|secret| (lent, secret)));
        let Some((lent, secret)) = found else {
            let target = format!("(not this account's, {} bytes)", name.len());
            self.0
                .refused(&mut counters, "account.host.secret.refused", &target);
            return Err(not_found("secret"));
        };
        // The record is written before the value leaves, once for each secret of the call, and a lookup that cannot
        // be recorded is not answered.
        if !counters.audited_secrets.contains(secret) {
            if let Err(error) = self.0.audit("account.host.secret", secret) {
                tracing::error!(%error, "audit record account.host.secret was not written");
                return Err(ProviderError::new(
                    Status::GUATIAO_ERR_INTERNAL,
                    "the lookup could not be audited, so it was refused",
                ));
            }
            counters.audited_secrets.insert(secret.to_owned());
        }
        drop(counters);
        lent.lease
            .expose(secret, |value| Secret::new(value.to_owned()))
            .map_err(|_| {
                ProviderError::new(
                    Status::GUATIAO_ERR_INTERNAL,
                    "the secret's lease is over, so it was refused",
                )
            })
    }
}

/// The egress lent for one call: the Station's own.
struct StationEgress(Arc<Shared>);

/// The methods a fetch may use.
const METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

/// What failed, in words that name no address, header or credential.
fn describe(error: &ureq::Error) -> &'static str {
    match error {
        ureq::Error::Timeout(_) => "the request timed out",
        ureq::Error::HostNotFound => "the host was not found",
        ureq::Error::Io(io) if io.kind() == io::ErrorKind::PermissionDenied => {
            "the address is not one a provider's fetch may reach"
        }
        ureq::Error::Io(_) | ureq::Error::ConnectionFailed => "the connection failed",
        ureq::Error::BodyExceedsLimit(_) => "the answer's body is past the limit",
        _ => "the request failed",
    }
}

impl StationEgress {
    fn agent(&self) -> ureq::Agent {
        let shared = &self.0;
        let config = ureq::Agent::config_builder()
            .timeout_global(shared.limits.timeout.get())
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            // Straight from the Station: a proxy named by the environment would resolve the target itself, past the
            // check of the address the connection is made to.
            .proxy(None)
            // The system's trust, as every other outbound call of AI6 has; only the connection, which
            // the guard must make itself, is not the system connector's.
            .tls_config(crate::tls::system_roots())
            .build();
        ureq::Agent::with_parts(
            config,
            DefaultConnector::default(),
            Guarded::new(&shared.allowed),
        )
    }

    /// Counts the request, and refuses it when the call may not make it.
    fn admit(&self, request: &HttpRequest) -> Result<Uri, ProviderError> {
        let shared = &self.0;
        let mut counters = shared.open()?;
        counters.fetches += 1;
        let refuse = |counters: &mut Counters, target: &str, error: ProviderError| {
            shared.refused(counters, "account.host.fetch.refused", target);
            error
        };
        if shared.limits.bytes.get() == Some(0) {
            return Err(refuse(
                &mut counters,
                "(fetches are off)",
                ProviderError::new(
                    Status::GUATIAO_ERR_UNSUPPORTED,
                    "fetches are off: station.accounts.host_fetch_bytes is 0",
                ),
            ));
        }
        if !shared.limits.fetches.allows(counters.fetches) {
            return Err(refuse(
                &mut counters,
                "(over the call's fetches)",
                busy("requests"),
            ));
        }
        if !METHODS.contains(&request.method.as_str()) {
            return Err(refuse(
                &mut counters,
                "(method not allowed)",
                bad("the method is not one a fetch may use"),
            ));
        }
        let origin = Uri::try_from(request.url.as_str())
            .ok()
            .and_then(|uri| Origin::of_uri(&uri).map(|origin| (uri, origin)));
        let Some((uri, origin)) = origin else {
            return Err(refuse(
                &mut counters,
                "(not an http or https address)",
                bad("only http and https addresses are fetched"),
            ));
        };
        if shared.limits.origins == FetchOrigins::Account && !shared.allowed.contains(&origin) {
            return Err(refuse(
                &mut counters,
                "(origin not this account's)",
                bad(
                    "the address is not one of this account's: a provider's fetch goes only to the addresses the account names",
                ),
            ));
        }
        if !shared.limits.bytes.allows(request.body.len()) {
            return Err(refuse(
                &mut counters,
                "(request body past the limit)",
                bad(&format!(
                    "the request's body is past the limit of {} bytes",
                    shared.limits.bytes
                )),
            ));
        }
        Ok(uri)
    }
}

impl Egress for StationEgress {
    fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, ProviderError> {
        let uri = self.admit(&request)?;
        let method = ureq::http::Method::from_bytes(request.method.as_bytes())
            .map_err(|_| bad("the method is not one"))?;
        let mut built = ureq::http::Request::builder().method(method).uri(uri);
        for header in &request.headers {
            built = built.header(header.name.as_str(), header.value.as_str());
        }
        // A slice has a known length, so the request carries a `Content-Length` and is never chunked.
        let built = built
            .body(request.body.as_slice())
            .map_err(|_| bad("a header is not valid"))?;
        let response = self.agent().run(built).map_err(|error| {
            let said = describe(&error);
            match error {
                ureq::Error::BodyExceedsLimit(_) => bad(said),
                _ => ProviderError::new(Status::GUATIAO_ERR_INTERNAL, said),
            }
        })?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| HttpHeader::new(name.as_str(), value))
            })
            .collect();
        let limits = self.0.limits;
        // ureq refuses a read past its limit, the read that finds the end of a body of exactly the limit included, so
        // it is asked for one byte more and the answer is held to the limit here.
        let limit = limits
            .bytes
            .get()
            .map_or(u64::MAX, |bound| bound.saturating_add(1));
        let body = response
            .into_body()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|error| match error {
                ureq::Error::BodyExceedsLimit(_) => bad(&format!(
                    "the answer's body is past the limit of {} bytes",
                    limits.bytes
                )),
                other => ProviderError::new(Status::GUATIAO_ERR_INTERNAL, describe(&other)),
            })?;
        if !limits.bytes.allows(body.len()) {
            return Err(bad(&format!(
                "the answer's body is past the limit of {} bytes",
                limits.bytes
            )));
        }
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
