// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The host the Station lends an account provider for one call: where the call runs, an egress, and the secrets of
//! the account the call is for.
//!
//! A provider reaches only what this host lends. Every lookup it does not allow answers `GUATIAO_ERR_NOT_FOUND`,
//! refusal and absence alike, and is audited:
//!
//! - **`egress`** is the call's own place and no other: the Theater a Run runs on, or the Station's own client for a
//!   call made for the Station. `""` names it, and so does the context's own `egress`; any other id (another
//!   Operation's, another Theater's) is refused, since AI6 has no egress two Operations share.
//! - **`secret`** answers a loadout secret the account's own record references, or the credential key of its kind
//!   that reads one (`api_key`), from the lease the call already holds. The audit record is written before the value
//!   is returned, and a failed audit refuses the lookup. No record holds a value.
//!
//! A request an [`Egress`] makes is `http` or `https` only, never follows a redirect, and sends and reads at most
//! `station.accounts.host_fetch_bytes` within `station.accounts.host_fetch_timeout`.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::Arc;

use ai6_api::account::{
    AccountHost, AccountHostContext, Egress, HttpHeader, HttpRequest, HttpResponse,
};
use guatiao::library::{Object, ProviderError};
use guatiao::{Secret, Status};

use crate::bounds::{Limit, TimeLimit};
use crate::directorates::m::theaters::Egress as TheaterEgress;
use crate::directorates::q::SecretLease;
use crate::directorates::registry::store::AuditRecord;
use crate::station::limits::AccountLimits;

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

/// How much one fetch may send, read and wait, from `[accounts]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchLimits {
    /// Bytes of a request's body and of an answer's.
    pub bytes: Limit,
    /// Time one request may take.
    pub timeout: TimeLimit,
}

impl From<&AccountLimits> for FetchLimits {
    fn from(limits: &AccountLimits) -> Self {
        Self {
            bytes: limits.host_fetch_bytes,
            timeout: limits.host_fetch_timeout,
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
}

/// The host of one account provider call, as the Station lends it.
pub struct StationAccountHost {
    context: AccountHostContext,
    /// The Theater egress the call runs under; `None` is the Station's own.
    theater: Option<TheaterEgress>,
    secrets: Option<Lent>,
    limits: FetchLimits,
    audit: HostAudit,
}

impl StationAccountHost {
    /// A host for a call made for the Station itself: `context` says where it runs, its egress is the Station's own,
    /// and it lends no secret until [`StationAccountHost::secrets`] says which.
    pub fn new(context: AccountHostContext, limits: FetchLimits, audit: HostAudit) -> Self {
        Self {
            context,
            theater: None,
            secrets: None,
            limits,
            audit,
        }
    }

    /// The call is made for a Run on the Theater `theater`, whose `egress` is the one the call runs under.
    #[must_use]
    pub fn in_theater(mut self, theater: &str, egress: TheaterEgress) -> Self {
        self.context.egress = Some(format!("theater:{theater}"));
        self.theater = Some(egress);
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

    /// The host as the object a provider slot takes.
    #[must_use]
    pub fn object(self) -> Object<dyn AccountHost> {
        self.into_object()
    }

    /// Writes one audit record for a lookup `action` of `target`, the lookup's own text made safe to store.
    fn audit(&self, action: &str, target: &str) -> io::Result<()> {
        let audit = &self.audit;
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
            target: storable(target),
            at: (audit.now)(),
        };
        (audit.write)(&record)
    }

    /// Records a refused lookup; one that cannot be recorded is logged, and the lookup is refused all the same.
    fn refused(&self, action: &str, target: &str, what: &str) -> ProviderError {
        if let Err(error) = self.audit(action, target) {
            tracing::error!(%error, "audit record {action} was not written");
        }
        not_found(what)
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

impl AccountHost for StationAccountHost {
    fn context(&self) -> Result<AccountHostContext, ProviderError> {
        Ok(self.context.clone())
    }

    fn egress(&self, id: &str) -> Result<Object<dyn Egress>, ProviderError> {
        let own = id.is_empty() || self.context.egress.as_deref() == Some(id);
        if !own {
            return Err(self.refused("account.host.egress.refused", id, "egress"));
        }
        Ok(StationEgress {
            theater: self.theater.clone(),
            limits: self.limits,
        }
        .into_object())
    }

    fn secret(&self, name: &str) -> Result<Secret<String>, ProviderError> {
        let found = self
            .secrets
            .as_ref()
            .and_then(|lent| lent.resolve(name).map(|secret| (lent, secret)));
        let Some((lent, secret)) = found else {
            return Err(self.refused("account.host.secret.refused", name, "secret"));
        };
        // The record is written before the value leaves, and a lookup that cannot be recorded is not answered.
        if let Err(error) = self.audit("account.host.secret", secret) {
            tracing::error!(%error, "audit record account.host.secret was not written");
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                "the lookup could not be audited, so it was refused",
            ));
        }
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

/// An egress lent for one call: a Theater's, or the Station's own.
struct StationEgress {
    theater: Option<TheaterEgress>,
    limits: FetchLimits,
}

impl StationEgress {
    fn agent(&self) -> Result<ureq::Agent, ProviderError> {
        let builder = ureq::Agent::config_builder()
            .timeout_global(self.limits.timeout.get())
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false);
        let builder = match &self.theater {
            // The Station's own: a plain client with the environment's proxies.
            None | Some(TheaterEgress::Station) => builder,
            Some(TheaterEgress::Direct) => builder.proxy(None),
            Some(TheaterEgress::Proxy(url)) => {
                let proxy = ureq::Proxy::new(url).map_err(|_| {
                    ProviderError::new(
                        Status::GUATIAO_ERR_UNSUPPORTED,
                        "the Theater's proxy address cannot be used",
                    )
                })?;
                builder.proxy(Some(proxy))
            }
            Some(TheaterEgress::Isolated) => {
                return Err(ProviderError::new(
                    Status::GUATIAO_ERR_UNSUPPORTED,
                    "this egress is isolated: it reaches nothing",
                ));
            }
        };
        Ok(builder.build().into())
    }
}

fn bad(message: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, message)
}

impl Egress for StationEgress {
    fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, ProviderError> {
        let scheme_ok = ["http://", "https://"].iter().any(|scheme| {
            request
                .url
                .get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        });
        if !scheme_ok {
            return Err(bad("only http and https addresses are fetched"));
        }
        let agent = self.agent()?;
        if !self.limits.bytes.allows(request.body.len()) {
            return Err(bad(&format!(
                "the request's body is past the limit of {} bytes",
                self.limits.bytes
            )));
        }
        let method = ureq::http::Method::from_bytes(request.method.as_bytes())
            .map_err(|_| bad("the method is not one"))?;
        let mut built = ureq::http::Request::builder()
            .method(method)
            .uri(request.url.as_str());
        for header in &request.headers {
            built = built.header(header.name.as_str(), header.value.as_str());
        }
        // A slice has a known length, so the request carries a `Content-Length` and is never chunked.
        let built = built
            .body(request.body.as_slice())
            .map_err(|_| bad("the address or a header is not valid"))?;
        let response = agent.run(built).map_err(|error| match error {
            ureq::Error::BodyExceedsLimit(_) => bad("the answer's body is past the limit"),
            // A Theater's proxy address may carry a credential: what failed is said without it.
            _ if matches!(self.theater, Some(TheaterEgress::Proxy(_))) => ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                "the request failed through the Theater's proxy",
            ),
            other => ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                &format!("the request failed: {other}"),
            ),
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
        // ureq refuses a read past its limit, the read that finds the end of a body of exactly the limit included, so
        // it is asked for one byte more and the answer is held to the limit here.
        let limit = self
            .limits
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
                    self.limits.bytes
                )),
                other => ProviderError::new(
                    Status::GUATIAO_ERR_INTERNAL,
                    &format!("the answer could not be read: {other}"),
                ),
            })?;
        if !self.limits.bytes.allows(body.len()) {
            return Err(bad(&format!(
                "the answer's body is past the limit of {} bytes",
                self.limits.bytes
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
