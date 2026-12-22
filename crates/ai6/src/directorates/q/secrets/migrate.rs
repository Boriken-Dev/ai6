//! Moving a secret from a file into the sealed Registry, as `ai6ctl secret migrate NAME --to
//! registry` asks a Station to.
//!
//! The Station checks before it writes: the scope's key record is the one M signed, and every
//! Station that holds the key holds it for the sealing key its certificate names now
//! ([`Vault::check_recipients`]). It then seals the file's value under the same name, points the
//! `[secret.<name>]` record at the Registry (keeping its environment variable, Operations and
//! green-ink keys), leases the sealed value once through the same provider a Run reads it with, and
//! compares a SHA-256 digest of what it leased with the file's. A failed check restores the record
//! as it was and takes the sealed value back out. The file is never touched: the answer says it may
//! be removed once the lease is verified, and that the value sat in a file and is to be rotated
//! (`ai6ctl secret rotate NAME`), which the plan of a dry run says too.
//!
//! A value, or what it was read from, is in no error, answer or record: the checks compare digests
//! inside the Station and say only which one failed.

use std::time::Duration;

use guatiao::{Alloc, Map};
use sha2::{Digest as _, Sha256};

use super::{SecretBroker, SecretLeaseRequest};
use crate::RosterErrorKind;
use crate::directorates::m::config::{ConfigProvider, ConfigRecord, ConfigScope, StoredRecord};
use crate::directorates::q::SecretFields;
use crate::directorates::q::SecretSource;
use crate::directorates::q::sealing::{Scope, SecretMover, SecretOutcome, Vault, VaultError};
use crate::directorates::q::secret_kind::REGISTRY_PROVIDER;
use crate::directorates::registry::sealed::SealedExpect;

/// How long the one lease that checks a moved value lasts when nothing shorter is set: it is
/// revoked as soon as its digest is read.
pub const CHECK_LEASE: Duration = Duration::from_secs(60);

/// What the answer says of the value once it has moved: it sat in a file, where copies of it
/// outlive the move, so the issuer should be given a new one. `{name}` is the secret's name.
const ROTATE_NOTE: &str = "the value sat in a file, and the file, its backups and any copy of it \
     still hold it: rotate it at its issuer, then seal the new value with \
     `ai6ctl secret rotate {name}` (the new value on standard input)";

/// The keys of a `[secret.<name>]` record that say how a Run is given the secret rather than where
/// it is read from: they stay as they were.
const KEPT: [&str; 5] = ["env", "green_ink", "kinds", "targets", "operations"];

/// The mover of a Station that has a broker over its providers and the configuration it reads,
/// which it may change.
pub struct StationMover {
    broker: SecretBroker,
    config: std::sync::Arc<dyn ConfigProvider>,
    lease: Duration,
}

impl std::fmt::Debug for StationMover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StationMover")
            .field("lease", &self.lease)
            .finish_non_exhaustive()
    }
}

fn refuse(why: impl Into<String>) -> VaultError {
    VaultError::Migration(why.into())
}

impl StationMover {
    /// A mover that reads each secret as `broker`'s catalog defines it, through the providers the
    /// broker finds (the `file` provider and the `registry` provider over this Station's vault),
    /// and changes `config`.
    pub fn new(broker: SecretBroker, config: std::sync::Arc<dyn ConfigProvider>) -> Self {
        Self {
            broker,
            config,
            lease: CHECK_LEASE,
        }
    }

    /// Holds the check's lease for `lease`: the shortest the Station's limits allow.
    #[must_use]
    pub fn lease(mut self, lease: Duration) -> Self {
        self.lease = lease;
        self
    }

    /// Where the `[secret.<name>]` record is held and what it is: this Station's own, else the
    /// global one, else none (the secret has every default, a file `<name>` in the Station's
    /// secrets directory) and the global scope it would be made in. The scope it is in must take
    /// changes.
    fn record_of(
        &self,
        vault: &Vault,
        name: &str,
    ) -> Result<(ConfigScope, Option<StoredRecord>), VaultError> {
        let scopes = [
            ConfigScope::of_station(vault.station()),
            ConfigScope::Global,
        ];
        let mut place = (ConfigScope::Global, None);
        for scope in scopes {
            let held = self
                .config
                .definitions(ConfigRecord::Secret, &scope)
                .map_err(|error| match error.kind() {
                    RosterErrorKind::ReadOnly => {
                        refuse("this Station's configuration takes no changes")
                    }
                    _ => refuse(format!("the secret records could not be read: {error}")),
                })?;
            if let Some((_, record)) = held.records.into_iter().find(|(key, _)| key == name) {
                if !held.writable {
                    return Err(refuse("this Station's configuration takes no changes"));
                }
                return Ok((scope, Some(record)));
            }
            if scope == ConfigScope::Global && !held.writable {
                return Err(refuse("this Station's configuration takes no changes"));
            }
            place.0 = scope;
        }
        Ok(place)
    }

    /// Puts the record back as it was before the move, or takes the one made out when there was
    /// none.
    fn restore(
        &self,
        place: &(ConfigScope, Option<StoredRecord>),
        name: &str,
        moved: &StoredRecord,
    ) -> Result<(), String> {
        match &place.1 {
            Some(old) => self
                .config
                .put_if(ConfigRecord::Secret, &place.0, name, Some(moved), old)
                .map(drop),
            None => self
                .config
                .remove(ConfigRecord::Secret, &place.0, name)
                .map(drop),
        }
        .map_err(|error| error.to_string())
    }

    /// Takes the value this move sealed back out of the Registry.
    fn unseal(vault: &Vault, name: &str, scope: &Scope) -> bool {
        vault.remove_value_in(name, scope).is_ok()
    }
}

/// The SHA-256 of `text`, hex.
fn digest(text: &str) -> String {
    use std::fmt::Write as _;
    Sha256::digest(text.as_bytes())
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// The record of the secret after the move: it reads `name` from the Registry under `scope`, and
/// keeps what it said of how a Run is given it.
fn moved_record(old: Option<&StoredRecord>, name: &str, scope: &Scope) -> StoredRecord {
    let mut record = StoredRecord::new();
    if let Some(old) = old {
        for key in KEPT {
            if let Some(value) = old.get(key) {
                record.insert(key, value.clone());
            }
        }
    }
    record.insert("provider", REGISTRY_PROVIDER);
    record.insert("key", name);
    record.insert("scope", scope.as_str());
    record
}

/// Where the moved secret is read from: the Registry's value `name` in `scope`.
fn registry_source(name: &str, scope: &Scope) -> Result<SecretSource, VaultError> {
    let mut fields = Map::new_in(Alloc::wiping());
    fields.set("scope", scope.as_str());
    let fields = SecretFields::new(&fields).map_err(|_| refuse("the fields cannot be held"))?;
    Ok(SecretSource {
        provider: REGISTRY_PROVIDER.to_owned(),
        key: name.to_owned(),
        fields,
    })
}

impl SecretMover for StationMover {
    fn migrate(
        &self,
        vault: &Vault,
        name: &str,
        scope: Option<&str>,
        dry_run: bool,
        now: f64,
    ) -> Result<SecretOutcome, VaultError> {
        let catalog = self.broker.catalog();
        let source = catalog.secret(name).source().clone();
        match catalog.provider_of(&source.provider) {
            "file" => {}
            REGISTRY_PROVIDER => {
                return Err(refuse(format!("{name} is read from the Registry already")));
            }
            other => {
                return Err(refuse(format!(
                    "{name} is read from provider {other:?}, not from a file"
                )));
            }
        }
        if vault.value_info(name)?.is_some() {
            return Err(refuse(format!(
                "the Registry already holds a value named {name}: it is never replaced by a move; \
                 remove it or rotate it instead"
            )));
        }
        let scope = Scope::parse(scope.unwrap_or("global"))?;
        let info = vault
            .check_recipients(&scope, now)
            .map_err(|error| match error {
                VaultError::NoScopeKey(_) => refuse(format!(
                    "scope {scope} has no key to seal under: write a first value there with \
                 `ai6ctl secret put --stations`"
                )),
                other => other,
            })?;
        let place = self.record_of(vault, name)?;
        let request =
            SecretLeaseRequest::with_ttl(vault.station(), format!("migrate-{name}"), self.lease)
                .map_err(|error| refuse(error.to_string()))?;
        let file = self
            .broker
            .lease_source(&source, name, &request)
            .map_err(|error| refuse(format!("the file could not be read: {error}")))?;
        let wanted = file
            .expose(name, digest)
            .map_err(|error| refuse(error.to_string()))?;
        let stations: Vec<String> = info.stations.iter().cloned().collect();
        let mut done = SecretOutcome {
            verb: "migrate".to_owned(),
            name: Some(name.to_owned()),
            scope: Some(scope.to_string()),
            key_id: Some(info.key_id.clone()),
            stations: stations.clone(),
            ..SecretOutcome::default()
        };
        if dry_run {
            done.would = vec![
                if vault.trust().accepts_unsigned() {
                    format!(
                        "trust: this Station accepts unsigned scope-key records, so no root \
                         checked scope {scope}'s"
                    )
                } else {
                    format!("trust: M's signature on scope {scope}'s key record verifies")
                },
                format!(
                    "recipients: {} can open what is sealed under scope {scope}'s key",
                    stations.join(", ")
                ),
                format!("seal {name} under scope {scope}, as the file's value"),
                format!(
                    "point [secret.{name}] (held {}) at the Registry",
                    if place.0 == ConfigScope::Global {
                        "for every Station".to_owned()
                    } else {
                        place.0.as_text()
                    }
                ),
                "lease the sealed value once from this Station and compare its digest with the \
                 file's"
                    .to_owned(),
                "restore the record and remove the sealed value if that check fails".to_owned(),
                ROTATE_NOTE.replace("{name}", name),
            ];
            return Ok(done);
        }
        let revision = file
            .expose(name, |value| {
                vault.write_value(name, &scope, value, SealedExpect::Absent, now)
            })
            .map_err(|error| refuse(error.to_string()))??;
        let _ = file.revoke();
        let moved = moved_record(place.1.as_ref(), name, &scope);
        if let Err(error) = self.config.put_if(
            ConfigRecord::Secret,
            &place.0,
            name,
            place.1.as_ref(),
            &moved,
        ) {
            Self::unseal(vault, name, &scope);
            return Err(refuse(format!(
                "the record was not changed, and the sealed value was taken back out: {error}"
            )));
        }
        let verified = registry_source(name, &scope).and_then(|registry| {
            let lease = self
                .broker
                .lease_source(&registry, name, &request)
                .map_err(|error| {
                    refuse(format!("the sealed value could not be leased: {error}"))
                })?;
            let leased = lease
                .expose(name, digest)
                .map_err(|error| refuse(error.to_string()))?;
            // Whatever the lease holds is cleared and revoked at its provider before the answer.
            let revoked = lease.revoke();
            if leased != wanted {
                return Err(refuse(
                    "the leased value's digest is not the file's".to_owned(),
                ));
            }
            revoked.map_err(|error| refuse(format!("the lease was not revoked: {error}")))
        });
        if let Err(failure) = verified {
            let restored = self.restore(&place, name, &moved);
            let unsealed = Self::unseal(vault, name, &scope);
            return Err(refuse(match (restored, unsealed) {
                (Ok(()), true) => format!(
                    "{failure}; the record is back as it was (read from the file) and the \
                     sealed value was taken back out"
                ),
                (Ok(()), false) => format!(
                    "{failure}; the record is back as it was (read from the file), but the \
                     sealed value could not be taken back out: remove it with \
                     `ai6ctl secret remove {name} --scope {scope}`"
                ),
                (Err(why), _) => format!(
                    "{failure}; the record could not be restored and still reads the Registry \
                     ({why}): set [secret.{name}] back to the file, then remove the sealed value"
                ),
            }));
        }
        done.revision = Some(revision);
        done.notes = vec![
            format!(
                "[secret.{name}] now reads the Registry; a lease from this Station returned the \
                 file's value (digests equal)"
            ),
            "the file is kept and may be removed now that the lease is verified".to_owned(),
            ROTATE_NOTE.replace("{name}", name),
        ];
        Ok(done)
    }
}
