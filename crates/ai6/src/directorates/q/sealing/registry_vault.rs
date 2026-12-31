//! The Registry's sealed values as a vault of Guácara's kind `guacara_secrets`.
//!
//! An item is a value (`value/<id>`), kept as [`items`] says, and sits in the place its scope names. This Station, or the
//! gateway, reads and writes what its own key is a member of the scope for. Any other item is listed with who can open it, and
//! a read or a write of it is [`Outcome::Sealed`]; taking it away needs no key.
//!
//! Whoever writes an item, removes it or holds it takes a named lease of the Registry for the moment that lasts, so those are
//! one step between processes and machines. The Registry's clock, which that lease tells, is what a hold ends by. The holds of
//! an item are the record `hold/<id>`, in which what proves a hold is only a digest.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use guacara_api::error::{bad_value, internal};
use guacara_api::kept::{KeptItem, remove_conflict, write_conflict};
use guacara_api::{
    Answer as _, Held, HoldAct, Holding, Holds, Host, ItemInfo, Listed, Listing, Looked, Looking,
    Outcome, Place, Placed, Placing, ProviderInfo, Read, Reading, Removing, SecretProvider,
    Writing, Written,
};
use guatiao::library::ProviderError;
use guatiao::value::wire;
use guatiao::{Alloc, FromValue as _, Schema as _, Secret, ToValue as _, Value};
use ring::rand::{SecureRandom as _, SystemRandom};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use super::envelope::{HOLD_PREFIX, HeldValue, hex};
use super::{NewValue, RegistrySecrets, Vault, VaultError, base64_text, from_base64, items};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::sealed::{SealedCopy, SealedExpect};

/// The longest id of an item, so that the names of its records fit the Registry's.
const LONGEST_ID: usize = 240;
/// How many leases the items share: two items that share one wait for each other, and no lease is left behind for each item.
const LOCKS: u8 = 64;
/// How long a writer that died keeps the others waiting.
const LOCK_LASTS: Duration = Duration::from_secs(10);
/// How long a call waits for the lease.
const LOCK_WAIT: Duration = Duration::from_secs(15);
/// How long it sleeps between two tries.
const LOCK_PAUSE: Duration = Duration::from_millis(20);
/// The one copy of a record of holds.
const HOLDS: &str = "holds";
/// The public field that says an item is the login of an account, which more than one machine renews.
const LOGIN_KIND: &str = "login_kind";

/// The vault over the values a [`Vault`] reads and writes. Who may ask for what is for whoever serves it to say.
#[derive(Debug, Clone)]
pub struct RegistryVault {
    vault: Arc<Vault>,
}

/// Why a call was not done: an outcome with words that hold no value, or a fault.
enum Trouble {
    Not(Outcome, String),
    Fault(ProviderError),
}

impl From<ProviderError> for Trouble {
    fn from(error: ProviderError) -> Self {
        Self::Fault(error)
    }
}

impl From<std::io::Error> for Trouble {
    fn from(error: std::io::Error) -> Self {
        VaultError::Registry(error).into()
    }
}

impl From<VaultError> for Trouble {
    fn from(error: VaultError) -> Self {
        let outcome = match &error {
            VaultError::NotFound => Outcome::Missing,
            VaultError::NotNamed => return Self::Not(Outcome::Sealed, SEALED.to_owned()),
            VaultError::Conflict { .. } => Outcome::Conflict,
            VaultError::Stale | VaultError::Rotating(_) => Outcome::Unavailable,
            VaultError::Registry(_) => {
                let why = "the Registry could not be read or written";
                return Self::Not(Outcome::Unreachable, why.to_owned());
            }
            VaultError::NoScopeKey(_)
            | VaultError::NoSigner
            | VaultError::NoTerm
            | VaultError::NoKey(_)
            | VaultError::Unverified(_)
            | VaultError::Uncertified(..)
            | VaultError::Refused(_)
            | VaultError::WrongScope => Outcome::Refused,
            VaultError::BadScope(_) => return Self::Fault(bad_value(error.to_string())),
            _ => return Self::Fault(internal(error.to_string())),
        };
        Self::Not(outcome, error.to_string())
    }
}

/// What a caller is told of an item this vault has no key for.
const SEALED: &str = "the item is kept under a key this vault does not hold";

/// The answer of `done`, or what `not` makes of why it was not.
fn settle<T>(
    done: Result<T, Trouble>,
    not: impl FnOnce(Outcome, String) -> T,
) -> Result<T, ProviderError> {
    match done {
        Ok(answer) => Ok(answer),
        Err(Trouble::Not(outcome, why)) => Ok(not(outcome, why)),
        Err(Trouble::Fault(error)) => Err(error),
    }
}

fn missing() -> Trouble {
    Trouble::Not(Outcome::Missing, "no such item".to_owned())
}

/// Sixteen bytes nobody can guess, as hex.
fn fresh() -> Result<Zeroizing<String>, ProviderError> {
    let mut bytes = Zeroizing::new([0; 16]);
    SystemRandom::new()
        .fill(bytes.as_mut())
        .map_err(|_| internal("the system's random generator failed"))?;
    Ok(Zeroizing::new(hex(bytes.as_ref())))
}

/// What the Registry keeps of what proves a hold.
fn digest(hold: &str) -> String {
    hex(&Sha256::digest(hold.as_bytes()))
}

/// The items' lease, for as long as it is kept.
struct Lock<'a> {
    registry: &'a dyn RegistryBackend,
    name: String,
    holder: Zeroizing<String>,
    /// The Registry's clock when it was taken, in milliseconds since 1970.
    now: u64,
}

impl<'a> Lock<'a> {
    fn take(registry: &'a dyn RegistryBackend, id: &str) -> Result<Self, Trouble> {
        let name = format!("vault-item/{}", Sha256::digest(id.as_bytes())[0] % LOCKS);
        let holder = fresh()?;
        let until = Instant::now() + LOCK_WAIT;
        loop {
            if let Some(lease) = registry.lease_acquire(&name, &holder, LOCK_LASTS, &|_| false)? {
                let now = Duration::try_from_secs_f64(lease.expires)
                    .unwrap_or_default()
                    .saturating_sub(LOCK_LASTS);
                return Ok(Self {
                    registry,
                    name,
                    holder,
                    now: u64::try_from(now.as_millis()).unwrap_or(u64::MAX),
                });
            }
            if Instant::now() >= until {
                let why = "others are writing in the vault: try again";
                return Err(Trouble::Not(Outcome::Unavailable, why.to_owned()));
            }
            std::thread::sleep(LOCK_PAUSE);
        }
    }

    /// The holds of the item `id`, and the revision of their record.
    fn holds(&self, id: &str) -> Result<(Holds, SealedExpect), Trouble> {
        let Some(record) = self.registry.sealed_value(&format!("{HOLD_PREFIX}{id}"))? else {
            return Ok((Holds::default(), SealedExpect::Absent));
        };
        let holds = record
            .copies
            .get(HOLDS)
            .and_then(|copy| from_base64(&copy.sealed))
            .and_then(|bytes| wire::decode_in(Alloc::wiping(), &bytes).ok())
            .and_then(|value| Holds::from_value(&value).ok())
            .ok_or_else(|| internal("the holds of an item cannot be read"))?;
        Ok((holds, SealedExpect::Revision(record.revision)))
    }

    fn keep_holds(
        &self,
        id: &str,
        holds: &Holds,
        expect: SealedExpect,
        station: &str,
    ) -> Result<(), Trouble> {
        let name = format!("{HOLD_PREFIX}{id}");
        if holds.is_empty(self.now) {
            self.registry.remove_sealed(&name)?;
            return Ok(());
        }
        let unkept = |_| internal("the holds of an item cannot be kept");
        let value = holds.to_value_in(Alloc::wiping()).map_err(unkept)?;
        let bytes = wire::to_bytes_exact(&value)
            .map_err(|_| internal("the holds of an item cannot be kept"))?;
        let copy = SealedCopy {
            key: String::new(),
            sealed: base64_text(&bytes),
        };
        let copies = BTreeMap::from([(HOLDS.to_owned(), copy)]);
        self.registry
            .store_sealed(&name, &copies, station, expect, RegistrySecrets::now())
            .map_err(VaultError::from)?;
        Ok(())
    }

    /// Why a request that names `hold` changes nothing now, when a hold of the item is in its way.
    fn held_back(
        &self,
        id: &str,
        hold: Option<&Secret<String>>,
        revision: Option<u64>,
    ) -> Result<Option<Written>, Trouble> {
        let hold = hold.map(|hold| Secret::new(digest(hold.expose())));
        let (holds, _) = self.holds(id)?;
        let in_the_way = holds.keeps_from_writing(hold.as_ref(), self.now);
        Ok(in_the_way.map(|(outcome, why)| {
            Written::not(outcome, why, revision.map(|revision| revision.to_string()))
        }))
    }
}

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        // One that cannot be given back lapses.
        drop(self.registry.lease_release(&self.name, &self.holder));
    }
}

/// An item of the vault as it was found, opened where this vault has the key.
struct Found {
    held: HeldValue,
    item: Option<KeptItem>,
}

impl Found {
    fn of(held: HeldValue) -> Result<Self, VaultError> {
        let item = match &held.value {
            Some(value) => Some(items::decode(value, held.info.revision)?),
            None => None,
        };
        Ok(Self { held, item })
    }

    fn info(&self) -> ItemInfo {
        let (id, place) = (&self.held.info.name, self.place());
        match &self.item {
            Some(item) => item.info(id).with_places(vec![place]),
            None => ItemInfo::new(id.as_str(), "")
                .with_revision(self.held.info.revision.to_string())
                .with_places(vec![place])
                .sealed_for(self.held.members.iter().cloned().collect()),
        }
    }

    fn place(&self) -> Place {
        Place::new([self.held.info.scope.as_str()])
    }
}

/// How a listing shows an item whose record cannot be read.
fn unreadable(id: &str) -> ItemInfo {
    let mut info = ItemInfo::new(id, "");
    info.status = Some("unreadable".to_owned());
    info
}

/// Whether the item `id` can be there at all.
fn fits(id: &str) -> bool {
    !id.is_empty() && id.len() <= LONGEST_ID && !id.contains(char::is_control)
}

/// What a write says of the scope of a new item.
fn new_value(options: Option<&Value>) -> Result<NewValue, ProviderError> {
    options.map_or_else(
        || Ok(NewValue::default()),
        |options| NewValue::from_value(options).map_err(|error| bad_value(error.to_string())),
    )
}

impl RegistryVault {
    /// The vault over `vault`.
    #[must_use]
    pub fn new(vault: Arc<Vault>) -> Self {
        Self { vault }
    }

    fn registry(&self) -> &dyn RegistryBackend {
        self.vault.registry()
    }

    fn find(&self, id: &str) -> Result<Option<Found>, Trouble> {
        if !fits(id) {
            return Ok(None);
        }
        let held = self.vault.held_value(id, &mut BTreeMap::new())?;
        Ok(held.map(Found::of).transpose()?)
    }

    /// The item `id`, opened.
    fn open(&self, id: &str) -> Result<KeptItem, Trouble> {
        let found = self.find(id)?.ok_or_else(missing)?;
        Ok(found.item.ok_or(VaultError::NotNamed)?)
    }

    fn write_item(&self, request: &Writing) -> Result<Written, Trouble> {
        if request.fields.iter().any(|field| field.name.is_empty()) {
            return Err(bad_value("a field needs a name").into());
        }
        let id = match &request.item {
            Some(id) if fits(id) => id.clone(),
            Some(_) => return Err(bad_value("this cannot be an item's id").into()),
            None => fresh()?.to_string(),
        };
        let options = new_value(request.options.as_ref())?;
        let lock = Lock::take(self.registry(), &id)?;
        let before = self.find(&id)?;
        let current = before.as_ref().map(|found| found.held.info.revision);
        if let Some(kept_back) = lock.held_back(&id, request.hold.as_ref(), current)? {
            return Ok(kept_back);
        }
        if let Some(conflict) = write_conflict(request, current) {
            return Ok(conflict);
        }
        let (scope, mut item, expect) = match before {
            Some(Found { held, item }) => {
                let item = item.ok_or(VaultError::NotNamed)?;
                let named = options.scope.is_some() || options.operation.is_some();
                if named && options.of()? != held.info.scope {
                    return Err(VaultError::WrongScope.into());
                }
                if request.expect.is_none() && is_account(&item) {
                    let why = "the login of an account is written over the revision that was read: name it";
                    let current = current.map(|revision| revision.to_string());
                    return Ok(Written::not(Outcome::Conflict, why, current));
                }
                let expect = SealedExpect::Revision(held.info.revision);
                (held.info.scope, item, expect)
            }
            None => {
                let scope = self.vault.scope_of_new(&options, RegistrySecrets::now())?;
                (scope, KeptItem::new(0), SealedExpect::Absent)
            }
        };
        item.apply(request, 0);
        let text = items::encode(&item)?;
        let now = RegistrySecrets::now();
        let revision = self.vault.write_value(&id, &scope, &text, expect, now)?;
        Ok(Written::done(Some(id), Some(revision.to_string())))
    }

    fn remove_item(&self, request: &Removing) -> Result<Written, Trouble> {
        let id = &request.item;
        if !fits(id) {
            return Err(missing());
        }
        let lock = Lock::take(self.registry(), id)?;
        // What cannot be read can still be taken away.
        let revision = self.vault.value_revision(id)?.ok_or_else(missing)?;
        if let Some(kept_back) = lock.held_back(id, request.hold.as_ref(), Some(revision))? {
            return Ok(kept_back);
        }
        if let Some(conflict) = remove_conflict(request, revision) {
            return Ok(conflict);
        }
        self.vault
            .remove_value_at(id, revision, RegistrySecrets::now())?;
        self.registry()
            .remove_sealed(&format!("{HOLD_PREFIX}{id}"))?;
        Ok(Written::done(Some(id.clone()), None))
    }

    fn hold_item(&self, request: &Holding) -> Result<Held, Trouble> {
        let id = &request.item;
        if !fits(id) {
            return Err(missing());
        }
        let lock = Lock::take(self.registry(), id)?;
        let item = self.open(id)?;
        let (mut holds, expect) = lock.holds(id)?;
        let mut asked = request.clone();
        asked.hold = request
            .hold
            .as_ref()
            .map(|hold| Secret::new(digest(hold.expose())));
        let mut made = None;
        // The first text asked for is what proves the hold, the second its public id.
        let mut held = holds.apply(&asked, item.uses_at_once(), lock.now, || {
            let text = fresh()?;
            if made.is_some() {
                return Ok(text.to_string());
            }
            let kept = digest(&text);
            made = Some(Secret::new(text.to_string()));
            Ok(kept)
        })?;
        if held.hold.is_some() {
            held.hold = if request.act == HoldAct::Take {
                made
            } else {
                request.hold.clone()
            };
        }
        if Holds::changed(&request.act, &held) {
            lock.keep_holds(id, &holds, expect, self.vault.station())?;
        }
        Ok(held)
    }

    fn list_items(&self, request: &Listing) -> Result<Listed, Trouble> {
        let mut keys = BTreeMap::new();
        let after = request.after.as_deref();
        let ids = self.vault.value_ids()?;
        let items = ids
            .into_iter()
            .filter(|id| after.is_none_or(|after| id.as_str() > after))
            .filter_map(|id| {
                let held = match self.vault.held_value(&id, &mut keys) {
                    Ok(held) => held?,
                    Err(error @ VaultError::Registry(_)) => {
                        return Some(Err(Trouble::from(error)));
                    }
                    // What is wrong with one item, or with the key of its scope, hides no other.
                    Err(_) => return Some(Ok(unreadable(&id))),
                };
                Some(Ok(
                    Found::of(held).map_or_else(|_| unreadable(&id), |found| found.info())
                ))
            });
        Listed::page(request, items)
    }
}

/// Whether `item` is the login of an account.
fn is_account(item: &KeptItem) -> bool {
    item.fields
        .iter()
        .any(|field| field.public && field.name == LOGIN_KIND)
}

impl SecretProvider for RegistryVault {
    fn describe(&self) -> Result<ProviderInfo, ProviderError> {
        let mut info = ProviderInfo::new("AI6");
        info.description = Some("The secrets AI6 keeps, each sealed to who may use it".to_owned());
        info.can_list = true;
        info.can_look = true;
        info.can_write = true;
        info.can_place = true;
        info.can_hold = true;
        info.write_options = Some(NewValue::schema().map_err(|error| internal(error.to_string()))?);
        Ok(info)
    }

    fn read(&self, request: Reading, _host: &dyn Host) -> Result<Value, ProviderError> {
        let read = self.open(&request.item).map(|item| item.read(&request));
        settle(read, Read::not)?.to_answer()
    }

    fn list(&self, request: Listing, _host: &dyn Host) -> Result<Listed, ProviderError> {
        settle(self.list_items(&request), |outcome, why| {
            Listed::not(outcome, why)
        })
    }

    fn look(&self, request: Looking, _host: &dyn Host) -> Result<Looked, ProviderError> {
        let found = self
            .find(&request.item)
            .and_then(|found| Ok(Looked::of(found.ok_or_else(missing)?.info())));
        settle(found, Looked::not)
    }

    fn write(&self, request: Writing, _host: &dyn Host) -> Result<Value, ProviderError> {
        settle(self.write_item(&request), |outcome, why| {
            Written::not(outcome, why, None)
        })?
        .to_answer()
    }

    fn remove(&self, request: Removing, _host: &dyn Host) -> Result<Written, ProviderError> {
        settle(self.remove_item(&request), |outcome, why| {
            Written::not(outcome, why, None)
        })
    }

    fn places(&self, request: Placing, _host: &dyn Host) -> Result<Placed, ProviderError> {
        let placed = (|| {
            let mut held = Vec::new();
            for id in self.vault.value_ids()? {
                match self.vault.value_info(&id) {
                    Ok(Some(info)) => held.push(vec![Place::new([info.scope.as_str()])]),
                    Err(error @ VaultError::Registry(_)) => return Err(error.into()),
                    // Removed, or a record that does not say where it is.
                    Ok(None) | Err(_) => {}
                }
            }
            let scopes = self.vault.scope_names()?;
            let known = scopes.iter().map(|scope| Place::new([scope.as_str()]));
            let items = held.iter().map(Vec::as_slice);
            Ok(Placed::gathered(&request, items, known, false))
        })();
        settle(placed, Placed::not)
    }

    fn hold(&self, request: Holding, _host: &dyn Host) -> Result<Value, ProviderError> {
        settle(self.hold_item(&request), |outcome, why| {
            Held::not(outcome, why)
        })?
        .to_answer()
    }
}

#[cfg(test)]
mod tests;
