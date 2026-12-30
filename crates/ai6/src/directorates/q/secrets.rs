//! Mission-scoped leases for secret references declared by an Agent loadout, each read or leased
//! from the [`SecretProvider`](super::secret_kind::SecretProvider) its definition names.

use super::secret_kind::{SecretKeeper, SecretSource};
use super::{Loadout, LoadoutCatalog};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zeroize::Zeroize;

use crate::bounds::TimeLimit;

/// A validated Station and Mission scope for one bounded lease.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretLeaseRequest {
    station: String,
    mission_id: String,
    ttl: Duration,
    scope: Option<(String, Vec<String>)>,
}

impl SecretLeaseRequest {
    /// Creates a request for a lease of `ttl`: more than zero, and a time this process can
    /// reach.
    pub fn with_ttl(
        station: impl Into<String>,
        mission_id: impl Into<String>,
        ttl: Duration,
    ) -> Result<Self, SecretError> {
        let station = station.into();
        let mission_id = mission_id.into();
        validate_identity(&station)?;
        validate_identity(&mission_id)?;
        validate_ttl(ttl, TimeLimit::UNBOUNDED)?;
        Ok(Self {
            station,
            mission_id,
            ttl,
            scope: None,
        })
    }

    /// Scopes the lease to a Run of `operation`, whose ancestors are `lineage`: a secret that
    /// lists Operations is leased only when one of them is among these. A request with no scope
    /// is the Station's own (a pool account, an overlay fetch) and is not checked.
    #[must_use]
    pub fn in_operation(mut self, operation: Option<&str>, lineage: Vec<String>) -> Self {
        self.scope = Some((operation.unwrap_or_default().to_owned(), lineage));
        self
    }

    /// Returns the requesting Station.
    pub fn station(&self) -> &str {
        &self.station
    }

    /// Returns the owning Mission ID.
    pub fn mission_id(&self) -> &str {
        &self.mission_id
    }

    /// Returns the requested lease lifetime.
    pub const fn ttl(&self) -> Duration {
        self.ttl
    }
}

/// Secret material that redacts formatting and clears its owned bytes on drop.
pub struct SecretValue(String);

impl SecretValue {
    /// Wraps a secret value returned by a trusted provider.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Exposes the value only for the duration of the supplied callback.
    pub fn expose<T>(&self, use_value: impl FnOnce(&str) -> T) -> T {
        use_value(&self.0)
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue([REDACTED])")
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// A rejected, expired or failed secret lease operation.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretError {
    /// Station or Mission identity is empty, too long or contains controls.
    InvalidIdentity,
    /// Requested lifetime is zero or exceeds the broker's configured maximum.
    InvalidTtl,
    /// The provider failed; its diagnostic is withheld.
    Backend,
    /// The provider answered something that is not a secret's value.
    InvalidResponse,
    /// The reference is not declared by the Agent loadout.
    AccessDenied,
    /// The lease has expired or has been revoked.
    Expired,
    /// The secret is not leased to the Operation the request is for.
    OutsideOperation,
    /// The secret was moved out of another record, and nobody with the right to it named it here.
    NotNamedHere,
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidIdentity => "invalid Station or Mission identity for secret lease",
            Self::InvalidTtl => "secret lease lifetime is outside the allowed range",
            Self::Backend => "secret backend request failed",
            Self::InvalidResponse => "secret backend returned an invalid lease response",
            Self::AccessDenied => "secret is not declared by this Agent loadout",
            Self::Expired => "secret lease is revoked or expired",
            Self::OutsideOperation => "secret is not leased to this Operation",
            Self::NotNamedHere => {
                "secret was moved out of another record and is given only to the place it came from and to \
                 the records a person with config.manage on config:secret names it in: one of them saves this record"
            }
        })
    }
}

impl std::error::Error for SecretError {}

/// A failed secret lease and the secret it failed on, when one is to blame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedSecretError {
    /// The secret's name; `None` for a failure that is not any one secret's.
    pub secret: Option<String>,
    /// What went wrong.
    pub error: SecretError,
}

impl NamedSecretError {
    fn of(secret: &str, error: SecretError) -> Self {
        Self {
            secret: Some(secret.to_owned()),
            error,
        }
    }

    fn none(error: SecretError) -> Self {
        Self {
            secret: None,
            error,
        }
    }
}

impl fmt::Display for NamedSecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.secret {
            Some(name) => write!(f, "secret {name}: {}", self.error),
            None => write!(f, "{}", self.error),
        }
    }
}

impl std::error::Error for NamedSecretError {}

/// Finds the provider a secret names: an instance by its name, or a loaded provider with its
/// default settings. Its error is the host's own text, which never holds a value.
pub type SecretProviderLookup = dyn Fn(&str) -> Result<Arc<SecretKeeper>, String> + Send + Sync;

/// Resolves only an Agent's declared references into bounded in-memory leases, each from the
/// provider its definition names.
pub struct SecretBroker {
    catalog: Arc<LoadoutCatalog>,
    providers: Arc<SecretProviderLookup>,
    max_ttl: TimeLimit,
}

impl SecretBroker {
    /// A broker reading each secret as `catalog` defines it ([`LoadoutCatalog::secret`]), from
    /// the provider `providers` finds, leasing for as long as a request asks.
    pub fn new(
        catalog: Arc<LoadoutCatalog>,
        providers: impl Fn(&str) -> Result<Arc<SecretKeeper>, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            catalog,
            providers: Arc::new(providers),
            max_ttl: TimeLimit::UNBOUNDED,
        }
    }

    /// Refuses a lease longer than `max_ttl`.
    #[must_use]
    pub fn max_ttl(mut self, max_ttl: TimeLimit) -> Self {
        self.max_ttl = max_ttl;
        self
    }

    /// Acquires the loadout's named values from their providers.
    pub fn lease(
        &self,
        loadout: &Loadout,
        request: SecretLeaseRequest,
    ) -> Result<SecretLease, SecretError> {
        self.lease_names(loadout, &loadout.secrets, request)
    }

    /// Acquires some of the loadout's named values; a name the loadout does not declare is
    /// [`SecretError::AccessDenied`], one moved out of another record that is not this loadout's
    /// [`SecretError::NotNamedHere`], and nothing is acquired. A provider that leases is asked
    /// for a lease of the request's time, and any other is read; whatever was leased is revoked
    /// when one fails.
    pub fn lease_names(
        &self,
        loadout: &Loadout,
        names: &[String],
        request: SecretLeaseRequest,
    ) -> Result<SecretLease, SecretError> {
        self.lease_names_named(loadout, names, request)
            .map_err(|failure| failure.error)
    }

    /// [`lease_names`](Self::lease_names), whose failure names the secret it failed on.
    pub fn lease_names_named(
        &self,
        loadout: &Loadout,
        names: &[String],
        request: SecretLeaseRequest,
    ) -> Result<SecretLease, NamedSecretError> {
        if let Some(name) = names.iter().find(|name| !loadout.secrets.contains(name)) {
            return Err(NamedSecretError::of(name, SecretError::AccessDenied));
        }
        if let Some(name) = names
            .iter()
            .find(|name| !self.catalog.may_give(loadout, name))
        {
            return Err(NamedSecretError::of(name, SecretError::NotNamedHere));
        }
        validate_ttl(request.ttl, self.max_ttl).map_err(NamedSecretError::none)?;
        if let Some((operation, lineage)) = &request.scope {
            let operation = (!operation.is_empty()).then_some(operation.as_str());
            if let Some(name) = names
                .iter()
                .find(|name| !self.catalog.secret(name).serves(operation, lineage))
            {
                return Err(NamedSecretError::of(name, SecretError::OutsideOperation));
            }
        }
        let names: BTreeSet<&String> = names.iter().collect();
        let mut values = BTreeMap::new();
        let mut leased = Vec::new();
        for name in names {
            match self.acquire(name, &request) {
                Ok((value, lease)) => {
                    values.insert(name.clone(), value);
                    leased.extend(lease);
                }
                Err(error) => {
                    drop(values);
                    revoke_all(&mut leased);
                    return Err(NamedSecretError::of(name, error));
                }
            }
        }
        Ok(SecretLease {
            station: request.station,
            mission_id: request.mission_id,
            values: Mutex::new(LeaseState {
                values,
                revoked: false,
                expires_at: Instant::now() + request.ttl,
            }),
            leased: Mutex::new(leased),
        })
    }

    /// The catalog this broker reads each secret's definition from.
    #[cfg(feature = "daemon")]
    pub(crate) fn catalog(&self) -> &LoadoutCatalog {
        &self.catalog
    }

    /// The value `source` names, read or leased as a Run's secret is and held under `label`, for a
    /// Station checking a secret it is moving: no loadout declares it.
    #[cfg(feature = "daemon")]
    pub(crate) fn lease_source(
        &self,
        source: &SecretSource,
        label: &str,
        request: &SecretLeaseRequest,
    ) -> Result<SecretLease, SecretError> {
        validate_ttl(request.ttl, self.max_ttl)?;
        let (value, lease) = self.acquire_source(source, request)?;
        Ok(SecretLease {
            station: request.station.clone(),
            mission_id: request.mission_id.clone(),
            values: Mutex::new(LeaseState {
                values: BTreeMap::from([(label.to_owned(), value)]),
                revoked: false,
                expires_at: Instant::now() + request.ttl,
            }),
            leased: Mutex::new(lease.into_iter().collect()),
        })
    }

    /// One secret's value, and the provider lease it came with, if any.
    fn acquire(
        &self,
        name: &str,
        request: &SecretLeaseRequest,
    ) -> Result<(SecretValue, Option<ProviderLease>), SecretError> {
        let definition = self.catalog.secret(name);
        self.acquire_source(definition.source(), request)
    }

    /// The value at `source`, and the provider lease it came with, if any.
    fn acquire_source(
        &self,
        source: &SecretSource,
        request: &SecretLeaseRequest,
    ) -> Result<(SecretValue, Option<ProviderLease>), SecretError> {
        let keeper = (self.providers)(&source.provider).map_err(|_| SecretError::Backend)?;
        keeper
            .check_fields(&source.fields)
            .map_err(|_| SecretError::Backend)?;
        let leased = keeper
            .lease(
                &source.key,
                &source.fields,
                request.ttl.as_secs_f64(),
                &request.station,
                &request.mission_id,
            )
            .map_err(|_| SecretError::Backend)?;
        let (value, lease) = match leased {
            Some(leased) => (
                leased.value,
                Some(ProviderLease {
                    keeper: keeper.clone(),
                    id: leased.lease,
                }),
            ),
            None => (
                keeper
                    .read(&source.key, &source.fields)
                    .map_err(|_| SecretError::Backend)?
                    .value,
                None,
            ),
        };
        if value.expose().is_empty() {
            let mut lease = lease.into_iter().collect();
            revoke_all(&mut lease);
            return Err(SecretError::InvalidResponse);
        }
        Ok((SecretValue::new(value.expose().as_str()), lease))
    }
}

impl fmt::Debug for SecretBroker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretBroker")
            .field("max_ttl", &self.max_ttl)
            .finish_non_exhaustive()
    }
}

/// A lease a provider issued, revoked at that provider.
struct ProviderLease {
    keeper: Arc<SecretKeeper>,
    id: String,
}

/// Revokes each of `leases` at its provider, keeping those that failed for another try.
fn revoke_all(leases: &mut Vec<ProviderLease>) -> bool {
    leases.retain(|lease| lease.keeper.revoke(&lease.id).is_err());
    leases.is_empty()
}

struct LeaseState {
    values: BTreeMap<String, SecretValue>,
    revoked: bool,
    expires_at: Instant,
}

/// Active Mission-scoped secret references held only in process memory.
pub struct SecretLease {
    station: String,
    mission_id: String,
    values: Mutex<LeaseState>,
    /// What the providers leased and have not yet revoked.
    leased: Mutex<Vec<ProviderLease>>,
}

impl SecretLease {
    /// Returns the Station that owns the lease.
    pub fn station(&self) -> &str {
        &self.station
    }

    /// Returns the Mission ID that owns the lease.
    pub fn mission_id(&self) -> &str {
        &self.mission_id
    }

    /// Returns the monotonic expiry deadline for this process.
    pub fn expires_at(&self) -> Instant {
        self.lock_state().expires_at
    }

    /// Returns whether values can currently be accessed.
    pub fn is_active(&self) -> bool {
        let state = self.lock_state();
        !state.revoked && Instant::now() < state.expires_at
    }

    /// Whether a provider issued one of its values for a time of its own, which [`renew`](Self::renew) cannot extend.
    #[cfg(feature = "daemon")]
    pub(crate) fn provider_issued(&self) -> bool {
        !self
            .leased
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    /// Lets the lease last `ttl` from now, when its values were only read and it is not revoked.
    #[cfg(feature = "daemon")]
    pub(crate) fn renew(&self, ttl: Duration) {
        if self.provider_issued() {
            return;
        }
        let mut state = self.lock_state();
        if !state.revoked
            && let Some(until) = Instant::now().checked_add(ttl)
        {
            state.expires_at = until;
        }
    }

    /// Returns declared reference names, never their values.
    pub fn names(&self) -> Vec<String> {
        self.lock_state().values.keys().cloned().collect()
    }

    /// Uses one declared value while holding the lease lock against concurrent revocation.
    ///
    /// The callback should be short and must not re-enter this lease.
    pub fn expose<T>(
        &self,
        name: &str,
        use_value: impl FnOnce(&str) -> T,
    ) -> Result<T, SecretError> {
        let mut state = self.lock_state();
        if state.revoked {
            return Err(SecretError::Expired);
        }
        if Instant::now() >= state.expires_at {
            state.revoked = true;
            state.values.clear();
            drop(state);
            self.revoke_backend()?;
            return Err(SecretError::Expired);
        }
        let value = state.values.get(name).ok_or(SecretError::AccessDenied)?;
        Ok(value.expose(use_value))
    }

    /// Clears local values and revokes each provider lease; safe to retry after failure.
    pub fn revoke(&self) -> Result<(), SecretError> {
        let mut state = self.lock_state();
        state.revoked = true;
        state.values.clear();
        drop(state);
        self.revoke_backend()
    }

    fn revoke_backend(&self) -> Result<(), SecretError> {
        let mut leased = self
            .leased
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if revoke_all(&mut leased) {
            Ok(())
        } else {
            Err(SecretError::Backend)
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, LeaseState> {
        self.values
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl fmt::Debug for SecretLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretLease")
            .field("station", &self.station())
            .field("mission_id", &self.mission_id())
            .field("names", &self.names())
            .field("expires_at", &self.expires_at())
            .field("active", &self.is_active())
            .finish()
    }
}

fn validate_identity(value: &str) -> Result<(), SecretError> {
    if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        Err(SecretError::InvalidIdentity)
    } else {
        Ok(())
    }
}

fn validate_ttl(value: Duration, maximum: TimeLimit) -> Result<(), SecretError> {
    if value.is_zero() || !maximum.allows(value) || Instant::now().checked_add(value).is_none() {
        Err(SecretError::InvalidTtl)
    } else {
        Ok(())
    }
}

#[cfg(feature = "daemon")]
pub(crate) mod migrate;
#[cfg(test)]
mod tests;
