//! What an instance holds and the rules that act on it, as plain Rust with no kind in sight.

use alloc::collections::BTreeMap;
use core::convert::Infallible;
use core::ops::Bound;
use core::time::Duration;
use std::hash::RandomState;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use guacara_api::error::{bad_value, unsupported};
use guacara_api::guatiao::library::ProviderError;
use guacara_api::guatiao::{FromValue, Schema, Secret};
use guacara_api::kept::{KeptField, KeptItem, check_write, remove_conflict, write_conflict};
use guacara_api::{
    Acted, Acting, ActionInfo, Field, Held, Holding, Holds, ItemInfo, Listed, Listing, Lock,
    Looked, Looking, Outcome, Place, Placed, Placing, Read, Reading, Removing, Unlocked, Unlocking,
    Writing, Written,
};

use crate::settings::MemorySettings;

/// The action that lends an item.
pub const CHECK_OUT: &str = "check_out";
/// The action that gives a lent item back.
pub const CHECK_IN: &str = "check_in";
/// The status of an item that is lent.
pub const CHECKED_OUT: &str = "checked_out";
/// The action of the provider itself that changes its password.
pub const SET_PASSWORD: &str = "set_password";

/// What `set_password` is given.
#[derive(FromValue, Schema)]
#[map(crate = ::guacara_api::guatiao)]
struct NewPassword {
    /// The password that unlocks this vault from now on.
    #[schema(title = "New password")]
    password: Secret<String>,
}

#[derive(Debug)]
struct Stored {
    kept: KeptItem,
    lendable: bool,
    leases: Vec<Lent>,
    holds: Holds,
}

#[derive(Debug)]
struct Lent {
    by: String,
    lease: String,
    until: Instant,
}

/// Everything one instance holds.
#[derive(Debug)]
pub struct Store {
    items: BTreeMap<String, Stored>,
    /// The last revision handed out: one counter for the whole instance, so a removed item that is written again
    /// never repeats a revision, and a revision says nothing of the value.
    revisions: u64,
    /// How many ids and leases were made, so no two are alike.
    made: u64,
    password: Option<Secret<String>>,
    locked: bool,
    lend: Duration,
    exclusive: bool,
}

impl Store {
    /// An empty store that is never locked.
    pub fn empty() -> Self {
        Self {
            items: BTreeMap::new(),
            revisions: 0,
            made: 0,
            password: None,
            locked: false,
            lend: Duration::from_secs(3600),
            exclusive: true,
        }
    }

    /// The store `settings` describe.
    ///
    /// # Errors
    ///
    /// A bad value for an item with no id, two with one id, a field with no name, or a lease of no time.
    pub fn from_settings(settings: MemorySettings) -> Result<Self, ProviderError> {
        if settings.lend_seconds == 0 {
            return Err(bad_value("lend_seconds must be at least 1"));
        }
        let mut store = Self::empty();
        store.lend = Duration::from_secs(settings.lend_seconds);
        store.exclusive = settings.exclusive_leases;
        store.locked = settings.password.is_some();
        store.password = settings.password;
        for seed in settings.items {
            if seed.id.is_empty() {
                return Err(bad_value("an item needs an id"));
            }
            if store.items.contains_key(&seed.id) {
                return Err(bad_value("two items have the same id"));
            }
            store.revisions += 1;
            let mut kept = KeptItem::new(store.revisions);
            kept.title = seed.title;
            if !seed.kind.is_empty() {
                kept.kind = seed.kind;
            }
            kept.hosts = seed.hosts;
            kept.places = Place::tidy(seed.places.iter().map(|text| Place::parse(text)).collect());
            for seeded in seed.fields {
                if seeded.name.is_empty() {
                    return Err(bad_value("a field needs a name"));
                }
                let mut field = Field::new(seeded.name, "");
                field.value = seeded.value;
                field.kind = Some(seeded.kind).filter(|kind| !kind.is_empty());
                field.public = seeded.public;
                kept.fields.push(KeptField::from(&field));
            }
            store.items.insert(
                seed.id,
                Stored {
                    kept,
                    lendable: seed.lendable,
                    leases: Vec::new(),
                    holds: Holds::default(),
                },
            );
        }
        Ok(store)
    }

    /// Whether any item can be checked out.
    pub fn has_lendable(&self) -> bool {
        self.items.values().any(|item| item.lendable)
    }

    /// Whether it can be locked.
    pub fn can_lock(&self) -> bool {
        self.password.is_some()
    }

    /// How it stands, with the actions of the instance itself while it is open.
    pub fn state(&self) -> Lock {
        if self.locked {
            return Lock::locked("locked with a password", true);
        }
        if self.password.is_none() {
            return Lock::unlocked();
        }
        let mut change = ActionInfo::default();
        change.name = SET_PASSWORD.to_owned();
        change.title = Some("Change the password".to_owned());
        change.form = NewPassword::schema().ok();
        Lock::unlocked().with_actions(vec![change])
    }

    /// Opens it for `request`'s secret: refused, as data, for one that is not the password.
    ///
    /// # Errors
    ///
    /// Unsupported when it has no password.
    pub fn unlock(&mut self, request: Unlocking) -> Result<Unlocked, ProviderError> {
        let Some(password) = &self.password else {
            return Err(unsupported("this instance has no password"));
        };
        let given = request
            .secret
            .as_ref()
            .map(|secret| secret.expose().as_bytes());
        if !same(password.expose().as_bytes(), given) {
            return Ok(Unlocked::not(
                Outcome::Refused,
                "the secret does not unlock it",
            ));
        }
        self.locked = false;
        Ok(Unlocked::done(self.state()))
    }

    /// Closes it.
    ///
    /// # Errors
    ///
    /// Unsupported when it has no password.
    pub fn lock(&mut self) -> Result<Lock, ProviderError> {
        if self.password.is_none() {
            return Err(unsupported("this instance has no password"));
        }
        self.locked = true;
        Ok(self.state())
    }

    /// What `request` asks for, or why it cannot be had.
    pub fn read(&mut self, request: &Reading) -> Read {
        if self.locked {
            return Read::not(Outcome::Locked, "locked");
        }
        self.expire();
        let Some(item) = self.items.get(&request.item) else {
            return Read::not(Outcome::Missing, "no such item");
        };
        let held = item.leases.iter().find(|lent| match &request.lease {
            Some(lease) => lent.lease == *lease.expose(),
            None => self.exclusive && lent.by == request.caller.who,
        });
        if request.lease.is_some() && held.is_none() {
            return Read::not(Outcome::Refused, "the lease is not current");
        }
        let mut read = item.kept.read(request);
        read.lease = held.map(|lent| Secret::new(lent.lease.clone()));
        read.expires_in = held.map(|lent| seconds_until(lent.until));
        read
    }

    /// A page of what it holds.
    pub fn list(&mut self, request: &Listing) -> Listed {
        if self.locked {
            return Listed::not(Outcome::Locked, "locked");
        }
        self.expire();
        let start = match &request.after {
            Some(after) => Bound::Excluded(after.as_str()),
            None => Bound::Unbounded,
        };
        let items = self.items.range::<str, _>((start, Bound::Unbounded));
        let infos = items.map(|(id, item)| Ok(info(id, item, self.exclusive)));
        let Ok(page) = Listed::page::<Infallible>(request, infos);
        page
    }

    /// The places its items sit in, beneath the one asked: folders made by the items in them, each writable.
    pub fn places(&self, request: &Placing) -> Placed {
        if self.locked {
            return Placed::not(Outcome::Locked, "locked");
        }
        let items = self.items.values().map(|item| item.kept.places.as_slice());
        Placed::gathered(request, items, [], true)
    }

    /// One item as it stands.
    pub fn look(&mut self, request: &Looking) -> Looked {
        if self.locked {
            return Looked::not(Outcome::Locked, "locked");
        }
        self.expire();
        match self.items.get(&request.item) {
            Some(item) => Looked::of(info(&request.item, item, self.exclusive)),
            None => Looked::not(Outcome::Missing, "no such item"),
        }
    }

    /// Keeps what `request` names.
    ///
    /// # Errors
    ///
    /// A bad value for an empty item id, a field with no name, or options, which it does not take.
    pub fn write(&mut self, mut request: Writing) -> Result<Written, ProviderError> {
        if self.locked {
            return Ok(Written::not(Outcome::Locked, "locked", None));
        }
        check_write(&request)?;
        self.expire();
        let id = match request.item.take() {
            Some(id) => id,
            None => self.fresh_id(),
        };
        let current = self.items.get(&id).map(|item| item.kept.revision);
        if let Some(kept_back) = self.held_back(&id, request.hold.as_ref()) {
            return Ok(kept_back);
        }
        if let Some(conflict) = write_conflict(&request, current) {
            return Ok(conflict);
        }
        self.revisions += 1;
        let revision = self.revisions;
        let item = self.items.entry(id.clone()).or_insert_with(|| Stored {
            kept: KeptItem::new(revision),
            lendable: false,
            leases: Vec::new(),
            holds: Holds::default(),
        });
        item.kept.apply(&request, revision);
        Ok(Written::done(Some(id), Some(revision.to_string())))
    }

    /// Removes the item `request` names.
    pub fn remove(&mut self, request: &Removing) -> Written {
        if self.locked {
            return Written::not(Outcome::Locked, "locked", None);
        }
        let Some(item) = self.items.get(&request.item) else {
            return Written::not(Outcome::Missing, "no such item", None);
        };
        if let Some(kept_back) = self.held_back(&request.item, request.hold.as_ref()) {
            return kept_back;
        }
        if let Some(conflict) = remove_conflict(request, item.kept.revision) {
            return conflict;
        }
        self.items.remove(&request.item);
        Written::done(Some(request.item.clone()), None)
    }

    /// Why the item `id` is not written or removed under `hold`, or under none.
    fn held_back(&self, id: &str, hold: Option<&Secret<String>>) -> Option<Written> {
        let nothing = Holds::default();
        let item = self.items.get(id);
        let (outcome, why) = item
            .map_or(&nothing, |item| &item.holds)
            .keeps_from_writing(hold, now_ms())?;
        let revision = item.map(|item| item.kept.revision.to_string());
        Some(Written::not(outcome, why, revision))
    }

    /// Does what `request` asks with the holds on an item.
    ///
    /// # Errors
    ///
    /// A bad value for a request that lacks what its act needs.
    pub fn hold(&mut self, request: &Holding) -> Result<Held, ProviderError> {
        if self.locked {
            return Ok(Held::not(Outcome::Locked, "locked"));
        }
        let made = &mut self.made;
        let Some(item) = self.items.get_mut(&request.item) else {
            return Ok(Held::not(Outcome::Missing, "no such item"));
        };
        let uses_at_once = item.kept.uses_at_once();
        let mut holds = item.holds.clone();
        let held = holds.apply(request, uses_at_once, now_ms(), || {
            *made += 1;
            Ok(new_lease(*made))
        })?;
        if Holds::changed(&request.act, &held) {
            item.holds = holds;
        }
        Ok(held)
    }

    /// Does the action `request` names, on an item or on the instance.
    ///
    /// # Errors
    ///
    /// A bad value for an action the instance does not have, or for input that is not what the action takes.
    pub fn act(&mut self, request: Acting) -> Result<Acted, ProviderError> {
        if self.locked {
            return Ok(Acted::not(Outcome::Locked, "locked", None));
        }
        let Some(id) = request.item.clone() else {
            return self.act_on_the_instance(&request);
        };
        if request.action != CHECK_OUT && request.action != CHECK_IN {
            return Err(bad_value(
                "the actions of an item are check_out and check_in",
            ));
        }
        self.expire();
        self.made += 1;
        let (lend, made, exclusive) = (self.lend, self.made, self.exclusive);
        let Some(item) = self.items.get_mut(&id) else {
            return Ok(Acted::not(Outcome::Missing, "no such item", None));
        };
        if !item.lendable {
            return Ok(Acted::not(Outcome::Refused, "the item is not lent", None));
        }
        let who = request.caller.who.as_str();
        let held_by_another = item.leases.iter().any(|lent| lent.by != who);
        let mut lease = None;
        if request.action == CHECK_OUT {
            if exclusive && held_by_another {
                return Ok(Acted::not(
                    Outcome::Waiting,
                    "it is checked out by another caller",
                    Some(info(&id, item, exclusive)),
                ));
            }
            let held = request.caller.seconds.map_or(lend, |seconds| {
                Duration::from_secs(seconds.max(1)).min(lend)
            });
            let until = Instant::now() + held;
            let kept = match item.leases.first_mut().filter(|_| exclusive) {
                Some(mine) => {
                    mine.until = until;
                    mine.lease.clone()
                }
                None => {
                    let fresh = new_lease(made);
                    item.leases.push(Lent {
                        by: who.to_owned(),
                        lease: fresh.clone(),
                        until,
                    });
                    fresh
                }
            };
            lease = Some((Secret::new(kept), seconds_until(until)));
        } else if let Some(named) = &request.lease {
            item.leases.retain(|lent| lent.lease != *named.expose());
        } else {
            if exclusive && held_by_another {
                return Ok(Acted::not(
                    Outcome::Refused,
                    "it is checked out by another caller",
                    Some(info(&id, item, exclusive)),
                ));
            }
            item.leases.retain(|lent| lent.by != who);
        }
        let acted = Acted::done(Some(info(&id, item, exclusive)));
        Ok(match lease {
            Some((lease, ends_in)) => acted.with_lease(Some(lease), Some(ends_in)),
            None => acted,
        })
    }

    fn act_on_the_instance(&mut self, request: &Acting) -> Result<Acted, ProviderError> {
        if request.action != SET_PASSWORD {
            return Err(bad_value("the action of the instance is set_password"));
        }
        if self.password.is_none() {
            return Ok(Acted::not(
                Outcome::Refused,
                "this instance has no password",
                None,
            ));
        }
        let Some(input) = &request.input else {
            return Err(bad_value("set_password takes a password"));
        };
        let new = NewPassword::from_value(input)
            .map_err(|_| bad_value("set_password takes a password"))?;
        if new.password.expose().is_empty() {
            return Err(bad_value("a password is not empty"));
        }
        self.password = Some(new.password);
        Ok(Acted::done(None))
    }

    /// An id no item has.
    fn fresh_id(&mut self) -> String {
        loop {
            self.made += 1;
            let id = format!("item-{}", self.made);
            if !self.items.contains_key(&id) {
                return id;
            }
        }
    }

    /// Ends the check outs whose time has run out.
    fn expire(&mut self) {
        let now = Instant::now();
        for item in self.items.values_mut() {
            item.leases.retain(|lent| lent.until > now);
        }
    }
}

fn info(id: &str, item: &Stored, exclusive: bool) -> ItemInfo {
    let action = |name: &str, title: &str| {
        let mut action = ActionInfo::default();
        name.clone_into(&mut action.name);
        action.title = Some(title.to_owned());
        action
    };
    let (status, ends_in, actions) = if !item.lendable {
        (None, None, Vec::new())
    } else if !exclusive {
        let mut actions = vec![action(CHECK_OUT, "Check out")];
        if !item.leases.is_empty() {
            actions.push(action(CHECK_IN, "Check in"));
        }
        (None, None, actions)
    } else {
        match item.leases.first() {
            Some(lent) => (
                Some(CHECKED_OUT.to_owned()),
                Some(seconds_until(lent.until)),
                vec![action(CHECK_IN, "Check in")],
            ),
            None => (None, None, vec![action(CHECK_OUT, "Check out")]),
        }
    };
    item.kept.info(id).with_status(status, ends_in, actions)
}

/// Milliseconds since 1970.
fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

/// Whole seconds from now to `end`, rounded up.
fn seconds_until(end: Instant) -> u64 {
    let left = end.saturating_duration_since(Instant::now());
    left.as_secs() + u64::from(left.subsec_nanos() > 0)
}

/// A lease no other is like: random, so a lease cannot be guessed from the one before.
fn new_lease(made: u64) -> String {
    use core::hash::BuildHasher;
    let (a, b) = (RandomState::new(), RandomState::new());
    format!("lease-{:016x}{:016x}", a.hash_one(made), b.hash_one(made))
}

/// Whether `given` is `password`, without stopping at the first byte that differs.
fn same(password: &[u8], given: Option<&[u8]>) -> bool {
    let Some(given) = given else { return false };
    let mut differs = password.len() ^ given.len();
    for (at, byte) in password.iter().enumerate() {
        differs |= usize::from(*byte ^ given.get(at).copied().unwrap_or(0));
    }
    differs == 0
}
