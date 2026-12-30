// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A provider of Guácara's kind `guacara_secrets`, used as a [`SecretProvider`] of AI6.
//!
//! A secret's `key` is the item, by its ID or by its exact title, and its further field `field` is the field of it; without one
//! the item's main field is read. A field that is not there is an error, never an empty value. Nobody is asked anything: a
//! provider that is locked, or that needs a person, is an error that says so.
//!
//! An item its provider lends is checked out for as long as the lease lasts, read under that lease and checked in when the
//! lease is revoked. Any other item is read.
//!
//! Every call ends at a deadline, on a thread of its own. A provider that never returns keeps its thread, so an instance
//! has at most [`RUNNING`] of them and refuses the next call.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use guacara_api::{
    Acted, Acting, Answer as _, Caller, Field, Host, ItemInfo, Listing, Looking, Outcome,
    ProviderInfo, Read, Reading, Run, Writing, Written,
};
use guatiao::library::ProviderError;
use guatiao::{Alloc, FromValue, Map, Schema, Secret, Status, ToValue, Value};

use super::secret_kind::{
    SecretAsk, SecretLeaseAsk, SecretLeased, SecretProvider, SecretProviderOffers, SecretRead,
    SecretStore, SecretStored,
};

/// How long one read or store may take, the search for the item included.
const DEADLINE: Duration = Duration::from_secs(60);
/// The most calls of one instance that may run at once.
const RUNNING: usize = 8;
/// The most pages of items a title is looked for in.
const PAGES: usize = 100;
/// What kind an item is that holds a browser's session, which is no secret to hand out.
const SESSION: &str = "session";
/// The action that lends an item.
const CHECK_OUT: &str = "check_out";
/// The action that gives a lent item back.
const CHECK_IN: &str = "check_in";

/// What one secret names besides its key.
#[derive(ToValue, FromValue, Schema, Default)]
#[map(crate = ::guatiao, deny_unknown_fields)]
struct ItemFields {
    /// The field of the item. Default: its main field, such as a login's password.
    #[schema(title = "Field")]
    field: Option<String>,
}

type Provider = Box<dyn guacara_api::SecretProvider>;

/// An item checked out for one lease.
struct Held {
    item: String,
    /// What the provider calls the check out, when it gave it a name.
    lease: Option<Secret<String>>,
    until: Instant,
}

impl Held {
    /// Whether both stand on one check out: a provider that lends an item once answers the same lease again.
    fn same(&self, other: &Self) -> bool {
        self.item == other.item && self.lease == other.lease
    }
}

/// What is checked out, by the lease's ID. Held over a check out or a check in, so that one never ends the other.
type Leases = Mutex<BTreeMap<String, Held>>;

/// A `guacara_secrets` provider as one of AI6's.
pub(crate) struct GuacaraSecrets {
    provider: Arc<Provider>,
    host: Arc<dyn Host>,
    running: Arc<AtomicUsize>,
    leases: Arc<Leases>,
    deadline: Duration,
}

impl GuacaraSecrets {
    pub(crate) fn new(provider: Provider) -> Self {
        Self {
            provider: Arc::new(provider),
            host: Arc::new(StationHost),
            running: Arc::default(),
            leases: Arc::default(),
            deadline: DEADLINE,
        }
    }

    #[cfg(test)]
    fn deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// Runs `work` on a thread of its own and waits for it until the deadline.
    fn timed<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Call) -> Result<T, ProviderError> + Send + 'static,
    ) -> Result<T, ProviderError> {
        self.timed_or(work, |_, _| ())
    }

    /// [`timed`](Self::timed), with what undoes `work` when it was done after the deadline.
    fn timed_or<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Call) -> Result<T, ProviderError> + Send + 'static,
        undo: impl FnOnce(&Call, T) + Send + 'static,
    ) -> Result<T, ProviderError> {
        let slot = Slot::take(&self.running).ok_or_else(|| {
            busy("the secret provider still works on earlier calls that did not end")
        })?;
        let call = Call {
            provider: self.provider.clone(),
            host: self.host.clone(),
            time: self.deadline,
            until: Instant::now() + self.deadline,
        };
        // With no room in it, what is sent was received.
        let (tell, told) = mpsc::sync_channel(0);
        std::thread::Builder::new()
            .name("secret-provider".to_owned())
            .spawn(move || {
                let _slot = slot;
                // Nobody listens any more once the deadline has passed.
                if let Err(mpsc::SendError(Ok(unheard))) = tell.send(work(&call)) {
                    undo(&call.anew(), unheard);
                }
            })
            .map_err(|_| internal("no thread could be started for the secret provider"))?;
        match told.recv_timeout(self.deadline) {
            Ok(answer) => answer,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                Err(busy("the secret provider did not answer in time"))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(internal("the secret provider stopped without an answer"))
            }
        }
    }
}

/// One of the calls an instance may run at once, given back when it ends.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(running: &Arc<AtomicUsize>) -> Option<Self> {
        let slot = Self(running.clone());
        // One too many is given back by the drop.
        (running.fetch_add(1, Ordering::AcqRel) < RUNNING).then_some(slot)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// One call and the time it has left.
struct Call {
    provider: Arc<Provider>,
    host: Arc<dyn Host>,
    time: Duration,
    until: Instant,
}

impl Call {
    /// The same with its whole time again, for giving back what a call that ran late has taken.
    fn anew(&self) -> Self {
        Self {
            provider: self.provider.clone(),
            host: self.host.clone(),
            time: self.time,
            until: Instant::now() + self.time,
        }
    }

    /// Who asks: a program nobody sits at, and how long it still waits.
    fn caller(&self) -> Result<Caller, ProviderError> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(busy("the secret provider did not answer in time"));
        }
        let mut caller = Caller::new("ai6");
        caller.deadline_ms = Some(u64::try_from(left.as_millis()).unwrap_or(u64::MAX));
        Ok(caller)
    }

    /// The item `key` names. An ID wins over a title, and a title two items have is refused.
    fn item(&self, key: &str, can: &ProviderInfo) -> Result<Found, ProviderError> {
        if can.can_look {
            let mut looking = Looking::default();
            key.clone_into(&mut looking.item);
            looking.caller = self.caller()?;
            let looked = self.provider.look(looking, &*self.host)?;
            match (&looked.outcome, &looked.item) {
                (Outcome::Done, Some(item)) => return allowed(item),
                (Outcome::Missing, _) if can.can_list => {}
                (outcome, _) => return Err(not_done(outcome, "the item")),
            }
        }
        if !can.can_list {
            return Ok(Found {
                id: key.to_owned(),
                lent: false,
            });
        }
        let mut found: Option<ItemInfo> = None;
        let mut after = None;
        for _ in 0..PAGES {
            let mut listing = Listing::default();
            listing.query = Some(key.to_owned());
            listing.after = after.take();
            listing.caller = self.caller()?;
            let listed = self.provider.list(listing, &*self.host)?;
            if !listed.outcome.is_done() {
                return Err(not_done(&listed.outcome, "the list of items"));
            }
            for item in listed.items {
                if item.id == key {
                    return allowed(&item);
                }
                if item.title.as_deref() == Some(key) {
                    if found.is_some() {
                        return Err(bad_value(
                            "two items have this name: name the item by its ID",
                        ));
                    }
                    found = Some(item);
                }
            }
            match listed.next {
                Some(next) => after = Some(next),
                None => {
                    return found
                        .as_ref()
                        .map_or_else(|| Err(not_done(&Outcome::Missing, "the item")), allowed);
                }
            }
        }
        Err(bad_value(
            "too many items are like this name: name the item by its ID",
        ))
    }

    fn read(&self, key: &str, field: Option<String>) -> Result<(Field, Read), ProviderError> {
        let item = self.item(key, &self.provider.describe()?)?;
        self.read_item(item.id, field, None)
    }

    fn read_item(
        &self,
        item: String,
        field: Option<String>,
        lease: Option<Secret<String>>,
    ) -> Result<(Field, Read), ProviderError> {
        let mut reading = Reading::default();
        reading.item = item;
        reading.fields = field.iter().cloned().collect();
        reading.lease = lease;
        reading.caller = self.caller()?;
        let mut read = Read::from_answer(&self.provider.read(reading, &*self.host)?)?;
        if !read.outcome.is_done() {
            return Err(not_done(&read.outcome, "the item"));
        }
        let at = match &field {
            Some(name) => read.fields.iter().position(|held| held.name == *name),
            None => (!read.fields.is_empty()).then_some(0),
        };
        let at = at.ok_or_else(|| {
            ProviderError::new(Status::GUATIAO_ERR_NOT_FOUND, "the item has no such field")
        })?;
        let held = read.fields.swap_remove(at);
        if held.encoding.is_some() {
            return Err(bad_value("the field holds bytes, not text"));
        }
        Ok((held, read))
    }

    /// Checks the item `key` names out for `holder`, for `time`, and reads it. One that is not lent is unsupported.
    fn lease(
        &self,
        key: &str,
        holder: &str,
        field: Option<String>,
        time: Duration,
        leases: &Leases,
    ) -> Result<SecretLeased, ProviderError> {
        let can = self.provider.describe()?;
        let not_lent = || {
            ProviderError::new(
                Status::GUATIAO_ERR_UNSUPPORTED,
                "this secret provider does not lend the item",
            )
        };
        if !can.can_act {
            return Err(not_lent());
        }
        let item = self.item(key, &can)?;
        if !item.lent {
            return Err(not_lent());
        }
        let mut leases = leases.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        // The same check out may serve a lease that lasts longer.
        let until = leases
            .values()
            .filter(|other| other.item == item.id)
            .map(|other| other.until)
            .fold(now + time, Instant::max);
        let left = until - now;
        let mut acting = Acting::default();
        acting.item = Some(item.id.clone());
        CHECK_OUT.clone_into(&mut acting.action);
        acting.caller = self.caller()?;
        acting.caller.on_behalf = Some(holder.to_owned());
        acting.caller.seconds = Some(left.as_secs() + u64::from(left.subsec_nanos() > 0));
        let acted = Acted::from_answer(&self.provider.act(acting, &*self.host)?)?;
        if !acted.outcome.is_done() {
            return Err(not_done(&acted.outcome, "the item"));
        }
        let held = Held {
            item: item.id,
            lease: acted.lease,
            until: now + time,
        };
        match self.read_item(held.item.clone(), field, held.lease.clone()) {
            Ok((field, _)) => {
                let lease = uuid::Uuid::new_v4().to_string();
                leases.insert(lease.clone(), held);
                Ok(SecretLeased {
                    lease,
                    value: field.value,
                })
            }
            Err(error) => {
                // What could not be read is the answer; a check in that fails as well ends by its time.
                let _ = self.anew().check_in(&held, &leases);
                Err(error)
            }
        }
    }

    /// Ends the lease `lease`, and keeps it for another try when that fails. One that is not there has ended.
    fn revoke(&self, lease: &str, leases: &Leases) -> Result<(), ProviderError> {
        let mut leases = leases.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(held) = leases.remove(lease) else {
            return Ok(());
        };
        let ended = self.check_in(&held, &leases);
        if ended.is_err() {
            leases.insert(lease.to_owned(), held);
        }
        ended
    }

    /// Gives `held` back, unless one of `others` stands on the same check out.
    fn check_in(&self, held: &Held, others: &BTreeMap<String, Held>) -> Result<(), ProviderError> {
        if others.values().any(|other| other.same(held)) {
            return Ok(());
        }
        let mut acting = Acting::default();
        acting.item = Some(held.item.clone());
        CHECK_IN.clone_into(&mut acting.action);
        acting.lease = held.lease.clone();
        acting.caller = self.caller()?;
        let acted = Acted::from_answer(&self.provider.act(acting, &*self.host)?)?;
        match acted.outcome {
            Outcome::Done | Outcome::Missing => Ok(()),
            outcome => Err(not_done(&outcome, "the item")),
        }
    }

    fn write(&self, store: SecretStore, field: Option<String>) -> Result<Written, ProviderError> {
        let can = self.provider.describe()?;
        if !can.can_write {
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_UNSUPPORTED,
                "this secret provider does not store",
            ));
        }
        let mut writing = Writing::default();
        match self.item(&store.key, &can) {
            Ok(item) => writing.item = Some(item.id),
            Err(error) if error.status == Status::GUATIAO_ERR_NOT_FOUND => {
                if store.expect.is_some() {
                    return Err(busy("the item is not there any more"));
                }
                writing.item = Some(store.key);
                writing.create_only = true;
            }
            Err(error) => return Err(error),
        }
        let name = field.unwrap_or_else(|| "password".to_owned());
        writing.fields = vec![Field::new(name, store.value.expose().as_str())];
        writing.expect = store.expect;
        writing.caller = self.caller()?;
        let written = Written::from_answer(&self.provider.write(writing, &*self.host)?)?;
        if written.outcome.is_done() {
            Ok(written)
        } else {
            Err(not_done(&written.outcome, "the item"))
        }
    }
}

/// An item whose secrets may be handed out.
struct Found {
    id: String,
    /// Whether its provider lends it. One that is checked out offers to be checked in.
    lent: bool,
}

/// `item` when its secrets may be handed out: not one that holds a browser's session or does not say what it is.
fn allowed(item: &ItemInfo) -> Result<Found, ProviderError> {
    if item.kind.is_empty() || item.kind == SESSION {
        return Err(ProviderError::new(
            Status::GUATIAO_ERR_REFUSED,
            "an item of this kind is not given out as a secret",
        ));
    }
    Ok(Found {
        id: item.id.clone(),
        lent: item
            .actions
            .iter()
            .any(|action| action.name == CHECK_OUT || action.name == CHECK_IN),
    })
}

/// What an outcome that is not done is as an error. The provider's own words are left out.
fn not_done(outcome: &Outcome, what: &str) -> ProviderError {
    let (status, why) = match outcome {
        Outcome::Missing => (Status::GUATIAO_ERR_NOT_FOUND, "is not there"),
        Outcome::Locked => (
            Status::GUATIAO_ERR_REFUSED,
            "is in a vault that is locked: give the provider's settings what opens it",
        ),
        Outcome::Unavailable => (Status::GUATIAO_ERR_GONE, "is in a vault this system lacks"),
        Outcome::Unreachable => (
            Status::GUATIAO_ERR_GONE,
            "is in a vault that cannot be reached now",
        ),
        Outcome::Waiting => (
            Status::GUATIAO_ERR_REFUSED,
            "waits for somebody to allow it",
        ),
        Outcome::NeedsInput => (
            Status::GUATIAO_ERR_REFUSED,
            "asks for something only a person can give",
        ),
        Outcome::Conflict => (Status::GUATIAO_ERR_BUSY, "changed since it was read"),
        Outcome::Ambiguous => (
            Status::GUATIAO_ERR_BAD_VALUE,
            "has a name others have too: name it by its ID",
        ),
        _ => (Status::GUATIAO_ERR_REFUSED, "was refused by its provider"),
    };
    ProviderError::new(status, &format!("{what} {why}"))
}

fn bad_value(why: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, why)
}

fn busy(why: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_BUSY, why)
}

fn internal(why: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_INTERNAL, why)
}

fn field_of(fields: &Map) -> Result<Option<String>, ProviderError> {
    ItemFields::from_value(&Value::from(fields.clone()))
        .map(|fields| fields.field.filter(|name| !name.is_empty()))
        .map_err(|_| bad_value("the secret's fields are not ones an item has"))
}

fn key_of(key: &str) -> Result<(), ProviderError> {
    if key.is_empty() {
        return Err(bad_value("the secret names no item in `key`"));
    }
    Ok(())
}

impl SecretProvider for GuacaraSecrets {
    fn read(&self, ask: &Value) -> Result<Value, ProviderError> {
        self.read_in(ask, Alloc::wiping())
    }

    fn read_in(&self, ask: &Value, alloc: Alloc) -> Result<Value, ProviderError> {
        let ask =
            SecretAsk::from_value(ask).map_err(|_| bad_value("not a request for a secret"))?;
        key_of(&ask.key)?;
        let field = field_of(&ask.fields)?;
        let (field, read) = self.timed(move |call| call.read(&ask.key, field))?;
        SecretRead {
            value: field.value,
            revision: read.revision,
        }
        .to_value_in(alloc)
        .map_err(|_| internal("the secret could not be handed over"))
    }

    fn fields(&self) -> Result<Value, ProviderError> {
        ItemFields::schema().map_err(|error| internal(&error.to_string()))
    }

    fn lease(&self, ask: &Value) -> Result<Value, ProviderError> {
        self.lease_in(ask, Alloc::wiping())
    }

    fn lease_in(&self, ask: &Value, alloc: Alloc) -> Result<Value, ProviderError> {
        let ask = SecretLeaseAsk::from_value(ask)
            .map_err(|_| bad_value("not a request for a lease of a secret"))?;
        key_of(&ask.key)?;
        let field = field_of(&ask.fields)?;
        let time = Duration::try_from_secs_f64(ask.ttl_secs)
            .ok()
            .filter(|time| Instant::now().checked_add(*time).is_some())
            .ok_or_else(|| bad_value("the lease has no time that can be kept"))?;
        let (leases, undone) = (self.leases.clone(), self.leases.clone());
        self.timed_or(
            move |call| call.lease(&ask.key, &ask.holder, field, time, &leases),
            // Nobody has the lease; what cannot be given back ends by its time.
            move |call, leased| drop(call.revoke(&leased.lease, &undone)),
        )?
        .to_value_in(alloc)
        .map_err(|_| internal("the secret could not be handed over"))
    }

    fn revoke(&self, lease: &str) -> Result<(), ProviderError> {
        let (lease, leases) = (lease.to_owned(), self.leases.clone());
        self.timed(move |call| call.revoke(&lease, &leases))
    }

    fn store(&self, request: &Value) -> Result<Value, ProviderError> {
        self.store_in(request, Alloc::wiping())
    }

    fn store_in(&self, request: &Value, alloc: Alloc) -> Result<Value, ProviderError> {
        let store = SecretStore::from_value(request)
            .map_err(|_| bad_value("not a request to keep a secret"))?;
        key_of(&store.key)?;
        let field = field_of(&store.fields)?;
        let written = self.timed(move |call| call.write(store, field))?;
        SecretStored {
            revision: written.revision,
        }
        .to_value_in(alloc)
        .map_err(|_| internal("the answer could not be handed over"))
    }
}

impl SecretProviderOffers for GuacaraSecrets {}

/// The variables a provider's program is started with: what finds programs and the user's folders. A Station's own
/// environment can hold credentials, so nothing else of it is passed on.
const PASSED: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "USERNAME",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
];

/// What a provider is lent: programs with a minimal environment, and the network as the system reaches it.
#[derive(Debug)]
struct StationHost;

impl Host for StationHost {
    fn run(&self, mut run: Run) -> Result<Value, ProviderError> {
        for (name, _) in std::env::vars_os() {
            // A name that is not text could not be named to be left out.
            let name = name
                .into_string()
                .map_err(|_| internal("the environment holds a name that is not text"))?;
            let given = run.env.iter().any(|var| same_variable(&var.name, &name));
            if !given && !PASSED.iter().any(|passed| same_variable(passed, &name)) {
                run.remove_env.push(name);
            }
        }
        guacara::ProcessHost.run(run)
    }

    fn fetch(&self, fetch: guacara_api::Fetch) -> Result<Value, ProviderError> {
        guacara::ProcessHost.fetch(fetch)
    }
}

fn same_variable(one: &str, other: &str) -> bool {
    if cfg!(windows) {
        one.eq_ignore_ascii_case(other)
    } else {
        one == other
    }
}

#[cfg(test)]
mod tests;
