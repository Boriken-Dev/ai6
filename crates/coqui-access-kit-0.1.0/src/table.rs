//! Typed tables a provider reads and writes through, whatever keeps them.
//!
//! A [`Table`] is the source of a provider's records: a [`MemoryTable`] built in code, a file
//! with a codec, a SQL database or an HTTP API are all tables, and the provider cannot tell
//! them apart. [`Reloading`] caches the latest [`Snapshot`] and refreshes it through
//! [`Table::changes_since`].

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use coqui_access::guatiao::library::ProviderError;
use coqui_access::{AccountInfo, AccountPut, PutIntent};

use checks::{Checks, Sorted};

mod checks;

pub use checks::{RecordChecks, SetAside};

/// Why a table could not answer. Messages never contain record contents or secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SourceError {
    /// The table cannot be written: the default of [`Table::put`] and [`Table::remove`].
    ReadOnly,
    /// The records or the request are not acceptable: out of bounds, duplicated, malformed.
    Invalid(String),
    /// The table could not be reached or read.
    Unavailable(String),
    /// The key is held already: [`Table::put_new`] of a key the table holds, a record of
    /// another kind holding the name, or a record that cannot be read.
    Taken,
    /// Another account holds the credential, or a `claim` names another owner's record.
    Others,
    /// The account holds as many credentials as allowed.
    Full,
    /// An administrator disabled the account, so an enrolment of the same owner cannot add or
    /// replace a credential.
    Disabled,
    /// Enrolling with an `owner` met an unowned record, or enrolling without an `owner` met
    /// an owned record.
    Unowned,
    /// There is no record to change.
    Missing,
    /// The record asked for, or one that may be it, is held and cannot be read or opened (its
    /// secrets sealed under a key no longer given, say). Never "no such record": a provider
    /// answers it as "could not find out", for reads and writes alike.
    Unreadable,
}

impl SourceError {
    /// An [`Invalid`](SourceError::Invalid) error.
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }

    /// An [`Unavailable`](SourceError::Unavailable) error.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable(reason.into())
    }

    /// What a provider answers when `table` could not be read: always
    /// `GUATIAO_ERR_INTERNAL`, "could not find out", whatever the reason. The message is
    /// `<table>: <reason>`, except [`Unreadable`](SourceError::Unreadable), whose message is
    /// fixed so [`coqui_access::error::is_unreadable`] tells it.
    pub fn reading(&self, table: &str) -> ProviderError {
        match self {
            Self::Unreadable => coqui_access::error::unreadable(),
            other => ProviderError::internal(&format!("{table}: {other}")),
        }
    }

    /// What a provider answers when `table` refused a change, or could not be opened from a
    /// configuration: [`ReadOnly`](SourceError::ReadOnly) is `GUATIAO_ERR_UNSUPPORTED`,
    /// [`Invalid`](SourceError::Invalid) `GUATIAO_ERR_BAD_VALUE`,
    /// [`Taken`](SourceError::Taken), [`Others`](SourceError::Others),
    /// [`Full`](SourceError::Full), [`Disabled`](SourceError::Disabled),
    /// [`Unowned`](SourceError::Unowned) and [`Unreadable`](SourceError::Unreadable) map to
    /// their [`coqui_access::error`] helpers, [`Missing`](SourceError::Missing) is
    /// `GUATIAO_ERR_NOT_FOUND`, and [`Unavailable`](SourceError::Unavailable) is
    /// `GUATIAO_ERR_INTERNAL`.
    pub fn writing(&self, table: &str) -> ProviderError {
        let message = format!("{table}: {self}");
        match self {
            Self::ReadOnly => ProviderError::unsupported(&message),
            Self::Invalid(_) => ProviderError::bad_value(&message),
            Self::Taken => coqui_access::error::taken(),
            Self::Others => coqui_access::error::others(),
            Self::Full => coqui_access::error::full(),
            Self::Disabled => coqui_access::error::disabled(),
            Self::Unowned => coqui_access::error::unowned(),
            Self::Missing => ProviderError::not_found(&message),
            Self::Unreadable => coqui_access::error::unreadable(),
            Self::Unavailable(_) => ProviderError::internal(&message),
        }
    }
}

impl fmt::Display for SourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadOnly => formatter.write_str("the table is read only"),
            Self::Taken => formatter.write_str("the key is held already"),
            Self::Others => formatter.write_str(coqui_access::error::OTHERS),
            Self::Full => formatter.write_str(coqui_access::error::FULL),
            Self::Disabled => formatter.write_str(coqui_access::error::DISABLED),
            Self::Unowned => formatter.write_str(coqui_access::error::UNOWNED),
            Self::Missing => formatter.write_str("there is no such record"),
            Self::Unreadable => formatter.write_str(coqui_access::error::UNREADABLE),
            Self::Invalid(reason) | Self::Unavailable(reason) => formatter.write_str(reason),
        }
    }
}

impl core::error::Error for SourceError {}

/// Which state of a table a [`Snapshot`] is: opaque, compared only for equality, and chosen
/// by the table. `0` is what a table that never changes may use for ever.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(u64);

impl Revision {
    /// A revision with this number.
    pub const fn new(number: u64) -> Self {
        Self(number)
    }

    /// The number.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A record a table can find again by name.
pub trait Keyed {
    /// What identifies this record in its table: a put with the same key replaces it.
    /// Borrowed when the record holds it as text, owned when it is written from a value.
    fn key(&self) -> Cow<'_, str>;

    /// Whose record it is: the account's name or id, so everything of one account can be
    /// removed at once. The key by default; a record of an account kept under another key (a
    /// pin, a passkey, a session) answers its account's, and a record of nobody's `None`.
    fn account(&self) -> Option<Cow<'_, str>> {
        Some(self.key())
    }
}

/// All the records of a table at one [`Revision`], in the table's order.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Snapshot<T> {
    /// Which state of the table this is.
    pub revision: Revision,
    /// The records.
    pub records: Vec<T>,
    /// The keys of records the table holds and could not read or open, left out of
    /// `records`. Such a record fails a [`Table::get`] of its own key only
    /// ([`SourceError::Unreadable`]) and is never written over. Empty for a table that reads all
    /// or nothing.
    pub unreadable: Vec<String>,
}

/// The records one [`Reloading::read`] or [`Reloading::put_with`] sees: those that can be used, and
/// the keys of those that cannot.
///
/// A record the table cannot read (sealed under a key no longer given, say), or that was read and
/// [set aside](Records::set_aside) for failing a check, is still held: its account is enrolled, and
/// must never look absent. So a provider asks by key with
/// [`key`](Records::key), by anything else with [`find`](Records::find), and both answer
/// [`SourceError::Unreadable`] where an unreadable record may be the one asked for. Only a
/// provider that has decided what the unreadable ones mean (listing them under their keys,
/// say) walks [`readable`](Records::readable) alone.
#[derive(Debug)]
pub struct Records<'a, T> {
    readable: &'a [T],
    unreadable: &'a [String],
    set_aside: &'a [SetAside<T>],
}

impl<T> Clone for Records<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Records<'_, T> {}

impl<'a, T: Keyed> Records<'a, T> {
    /// The records that were read, `unreadable` the keys of those that were not.
    pub fn new(readable: &'a [T], unreadable: &'a [String]) -> Self {
        Self {
            readable,
            unreadable,
            set_aside: &[],
        }
    }

    /// The records that were read and pass their checks. The others are in
    /// [`unreadable`](Records::unreadable): a search here that finds nothing does not mean nobody.
    pub fn readable(&self) -> &'a [T] {
        self.readable
    }

    /// The keys of the records held that could not be read or opened, and of those set aside, each
    /// once. A key is as the table holds it, so one set aside for its name may be of any length and
    /// hold control characters: escape it in a log.
    pub fn unreadable(&self) -> &'a [String] {
        self.unreadable
    }

    /// The records that were read and fail a check, with the reason of each: empty unless the
    /// [`Reloading`] was made with [`checked`](Reloading::checked).
    pub fn set_aside(&self) -> &'a [SetAside<T>] {
        self.set_aside
    }

    /// The accounts of the records in [`unreadable`](Records::unreadable), for a provider's
    /// [`accounts`](coqui_access::Accounts::accounts): each
    /// [`AccountInfo::unreadable_at`] its key, one set aside with its reason and the owner
    /// `owner_of` finds in it. Records of one key are listed once, or once for each owner.
    pub fn unreadable_accounts(&self, owner_of: impl Fn(&T) -> Option<&str>) -> Vec<AccountInfo> {
        let mut accounts: Vec<AccountInfo> = Vec::with_capacity(self.unreadable.len());
        for key in self.unreadable {
            let mut lost = true;
            for aside in self
                .set_aside
                .iter()
                .filter(|aside| aside.record.key() == *key)
            {
                lost = false;
                let account = AccountInfo {
                    unreadable_reason: Some(aside.reason.to_owned()),
                    owner: owner_of(&aside.record).map(str::to_owned),
                    ..AccountInfo::unreadable_at(key)
                };
                if !accounts.contains(&account) {
                    accounts.push(account);
                }
            }
            if lost {
                accounts.push(AccountInfo::unreadable_at(key));
            }
        }
        accounts
    }

    /// The record with `key`, or `None` when nobody holds it.
    ///
    /// # Errors
    ///
    /// [`SourceError::Unreadable`] when the record with `key` cannot be read.
    pub fn key(&self, key: &str) -> Result<Option<&'a T>, SourceError> {
        if self.unreadable.iter().any(|held| held == key) {
            return Err(SourceError::Unreadable);
        }
        Ok(self.readable.iter().find(|record| record.key() == key))
    }

    /// The first record that was read for which `which` holds; `None` only when no record
    /// could be it.
    ///
    /// # Errors
    ///
    /// [`SourceError::Unreadable`] when `which` holds for a record set aside, whoever else it holds
    /// for, and when none that was read is it and some could not be read: one of those may be.
    pub fn find(&self, mut which: impl FnMut(&T) -> bool) -> Result<Option<&'a T>, SourceError> {
        if self.set_aside.iter().any(|aside| which(&aside.record)) {
            return Err(SourceError::Unreadable);
        }
        match self.readable.iter().find(|record| which(record)) {
            Some(found) => Ok(Some(found)),
            None if self.unreadable.is_empty() => Ok(None),
            None => Err(SourceError::Unreadable),
        }
    }
}

impl<T> Snapshot<T> {
    /// A snapshot of `records` at `revision`, every record read.
    pub fn new(revision: Revision, records: Vec<T>) -> Self {
        Self {
            revision,
            records,
            unreadable: Vec::new(),
        }
    }
}

/// What [`Table::update`] is given to decide a change: the records read, and the record to
/// put, if any.
pub type Update<'a, T> = dyn FnMut(&[T]) -> Result<Option<T>, SourceError> + 'a;

/// What [`Table::update_one`] is given to decide a change to one record: that record as the
/// table holds it (`None` when there is none), and the record to put, if any.
pub type UpdateOne<'a, T> = dyn FnMut(Option<&T>) -> Result<Option<T>, SourceError> + 'a;

/// Changes to apply to a [`Table`] in one write: records to remove by key and records to put.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TableChange<T> {
    /// Keys to remove, in the same write before `put` runs.
    pub remove: Vec<String>,
    /// Records to put, replacing any record of the same key.
    pub put: Vec<T>,
}

impl<T> Default for TableChange<T> {
    fn default() -> Self {
        Self {
            remove: Vec::new(),
            put: Vec::new(),
        }
    }
}

impl<T> TableChange<T> {
    /// No change: writes nothing.
    pub fn none() -> Self {
        Self::default()
    }

    /// Puts one record.
    pub fn put_one(record: T) -> Self {
        Self {
            remove: Vec::new(),
            put: vec![record],
        }
    }

    /// Removes one key.
    pub fn remove_one(key: impl Into<String>) -> Self {
        Self {
            remove: vec![key.into()],
            put: Vec::new(),
        }
    }

    /// Removes `remove` and puts `put` in the same write.
    pub fn replace_with(remove: Vec<String>, put: Vec<T>) -> Self {
        Self { remove, put }
    }

    /// Whether this writes nothing at all.
    pub fn is_empty(&self) -> bool {
        self.remove.is_empty() && self.put.is_empty()
    }
}

/// What [`Table::mutate`] is given to decide a multi-record change: the records read, and the
/// keys to remove and records to put in one write.
pub type Mutate<'a, T> = dyn FnMut(&[T]) -> Result<TableChange<T>, SourceError> + 'a;

/// Where a provider's records of type `T` come from, and optionally go to.
///
/// Implementations are free to keep records anywhere. They must be cheap to ask for changes:
/// [`Reloading`] calls [`changes_since`](Table::changes_since) on every use.
pub trait Table<T>: Send + Sync {
    /// Every record, with the revision they are at.
    ///
    /// # Errors
    ///
    /// Returns an error when the table cannot be read or its contents are unacceptable.
    fn load(&self) -> Result<Snapshot<T>, SourceError>;

    /// The records again when the table is no longer at revision `since`, else `None`.
    ///
    /// The default loads and compares revisions; a table that can tell cheaply overrides it.
    ///
    /// # Errors
    ///
    /// As [`load`](Table::load).
    fn changes_since(&self, since: Revision) -> Result<Option<Snapshot<T>>, SourceError> {
        let snapshot = self.load()?;
        Ok((snapshot.revision != since).then_some(snapshot))
    }

    /// Adds `record`, or replaces the one with the same [`Keyed::key`].
    ///
    /// # Errors
    ///
    /// [`SourceError::ReadOnly`] by default.
    fn put(&self, record: T) -> Result<(), SourceError> {
        let _ = record;
        Err(SourceError::ReadOnly)
    }

    /// Adds `record`, which must be new: [`SourceError::Taken`] when its key is held, by a
    /// record or by one the table cannot read, and then nothing is written.
    ///
    /// The default is [`update_one`](Table::update_one), refusing when there is a record, so
    /// it is as atomic as the table's `update_one`.
    ///
    /// # Errors
    ///
    /// [`SourceError::Taken`]; else as [`update_one`](Table::update_one).
    fn put_new(&self, record: T) -> Result<(), SourceError>
    where
        T: Keyed,
    {
        let key = record.key().into_owned();
        let mut record = Some(record);
        self.update_one(&key, &mut |current| match current {
            Some(_) => Err(SourceError::Taken),
            None => record
                .take()
                .map(Some)
                .ok_or_else(|| SourceError::invalid("the table asked twice")),
        })
        .map_err(|refused| match refused {
            SourceError::Unreadable => SourceError::Taken,
            other => other,
        })
    }

    /// Removes the record with this key; `true` when there was one.
    ///
    /// # Errors
    ///
    /// [`SourceError::ReadOnly`] by default.
    fn remove(&self, key: &str) -> Result<bool, SourceError> {
        let _ = key;
        Err(SourceError::ReadOnly)
    }

    /// Reads the records, lets `make` decide from them what to put (`None` puts nothing),
    /// and puts it.
    ///
    /// A table shared with another process overrides this to hold a lock from the read to
    /// the write, so `make` always sees the records its result replaces into. The default
    /// is a read and a put with nothing between them, which is as safe as the table's own
    /// `put`.
    ///
    /// # Errors
    ///
    /// When the table cannot be read, `make` refuses, or the put fails
    /// ([`SourceError::ReadOnly`] for a read-only table).
    fn update(&self, make: &mut Update<'_, T>) -> Result<(), SourceError> {
        let snapshot = self.load()?;
        match make(&snapshot.records)? {
            Some(record) => self.put(record),
            None => Ok(()),
        }
    }

    /// Reads the records, lets `make` decide keys to remove and records to put, and applies
    /// them. `MemoryTable`, `FileTable` and `DbTable` run the whole change in one write under
    /// their lock.
    ///
    /// The default decides inside [`update`](Table::update) and puts one record there; a change
    /// of several is then written one by one, so a table that several processes share implements
    /// this itself.
    ///
    /// # Errors
    ///
    /// When the table cannot be read, `make` refuses, or a removal or put fails.
    fn mutate(&self, make: &mut Mutate<'_, T>) -> Result<(), SourceError>
    where
        T: Keyed,
    {
        // Decided inside `update`, so that a table which locks there decides on what it holds.
        let mut more = TableChange::none();
        self.update(&mut |records| {
            let mut change = make(records)?;
            if change.remove.is_empty() && change.put.len() == 1 {
                return Ok(change.put.pop());
            }
            more = change;
            Ok(None)
        })?;
        let change = more;
        for key in &change.remove {
            self.remove(key)?;
        }
        for record in change.put {
            self.put(record)?;
        }
        Ok(())
    }

    /// The record with this key, or `None`.
    ///
    /// The default loads every record and picks one, so a table that can find a record by
    /// its key (a database, an API, a record per file) overrides it: then a record that
    /// cannot be read is an error for its own key only, and a caller that serves one
    /// person at a time pays for one record.
    ///
    /// # Errors
    ///
    /// When the table, or this record, cannot be read, or the table holds several with this key
    /// ([`SourceError::Unreadable`]).
    fn get(&self, key: &str) -> Result<Option<T>, SourceError>
    where
        T: Keyed,
    {
        let snapshot = self.load()?;
        if snapshot.unreadable.iter().any(|held| held == key) {
            return Err(SourceError::Unreadable);
        }
        only_one(
            snapshot
                .records
                .into_iter()
                .filter(|record| record.key() == key),
        )
    }

    /// Like [`update`](Table::update), for the one record with this key: `make` is given
    /// that record (or `None`) as the table holds it under its lock, and what it returns is
    /// put.
    ///
    /// The default is [`update`](Table::update) with the other records left out of
    /// `make`'s view; override it with [`get`](Table::get) to read one record.
    ///
    /// # Errors
    ///
    /// When the table or this record cannot be read, the table holds several with this key
    /// ([`SourceError::Unreadable`]), `make` refuses, or the put fails.
    fn update_one(&self, key: &str, make: &mut UpdateOne<'_, T>) -> Result<(), SourceError>
    where
        T: Keyed,
    {
        self.update(&mut |records| {
            make(only_one(
                records.iter().filter(|record| record.key() == key),
            )?)
        })
    }

    /// Puts `record` in place of whatever is held under its key, readable or not: an
    /// administrator's way out of a record that cannot be read, which [`put`](Table::put)
    /// refuses to write over.
    ///
    /// The default removes and then puts, with a moment between them when nobody holds the
    /// key. A table that keeps unreadable records does it in one write, so that an account is
    /// never seen without one.
    ///
    /// # Errors
    ///
    /// [`SourceError::ReadOnly`] by default, else when the table cannot be written.
    fn replace(&self, record: T) -> Result<(), SourceError>
    where
        T: Keyed,
    {
        self.remove(&record.key())?;
        self.put(record)
    }

    /// Removes every record `condition` holds for, and answers how many went.
    ///
    /// The default loads the records and removes each through [`remove`](Table::remove), a
    /// write apiece, so a table that rewrites itself on every write overrides it to remove
    /// them all in one. Nothing matching writes nothing, so a read-only table answers 0.
    ///
    /// # Errors
    ///
    /// When the table cannot be read or a removal fails ([`SourceError::ReadOnly`] for a
    /// read-only table holding a matching record).
    fn remove_where(&self, condition: &mut dyn FnMut(&T) -> bool) -> Result<usize, SourceError>
    where
        T: Keyed,
    {
        let snapshot = self.load()?;
        let mut removed = 0;
        for record in snapshot.records.iter().filter(|record| condition(record)) {
            if self.remove(&record.key())? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Every readable record whose [`Keyed::account`] is `account`.
    ///
    /// The default loads every record and keeps those that match; a table indexed by account
    /// overrides it to read only theirs.
    ///
    /// # Errors
    ///
    /// As [`load`](Table::load).
    fn of_account(&self, account: &str) -> Result<Vec<T>, SourceError>
    where
        T: Keyed,
    {
        Ok(self
            .load()?
            .records
            .into_iter()
            .filter(|record| record.account().as_deref() == Some(account))
            .collect())
    }

    /// Removes every record whose [`Keyed::account`] is `account` (unreadable ones included
    /// when the table keeps whose each row is), and answers how many went.
    ///
    /// The default calls [`remove_where`](Table::remove_where).
    ///
    /// # Errors
    ///
    /// As [`remove_where`](Table::remove_where).
    fn remove_account(&self, account: &str) -> Result<usize, SourceError>
    where
        T: Keyed,
    {
        self.remove_where(&mut |record| record.account().as_deref() == Some(account))
    }
}

/// The one record there is, if any: of several with one key nobody can say which is meant.
fn only_one<R>(mut held: impl Iterator<Item = R>) -> Result<Option<R>, SourceError> {
    let first = held.next();
    match held.next() {
        None => Ok(first),
        Some(_) => Err(SourceError::Unreadable),
    }
}

/// A table kept in memory, built in code. It is writable and its revision counts the
/// changes made to it.
pub struct MemoryTable<T> {
    state: Mutex<(u64, Vec<T>)>,
}

impl<T> fmt::Debug for MemoryTable<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MemoryTable")
            .finish_non_exhaustive()
    }
}

impl<T> Default for MemoryTable<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> MemoryTable<T> {
    /// An empty table.
    pub fn new() -> Self {
        Self {
            state: Mutex::new((0, Vec::new())),
        }
    }

    /// A table holding `records`, in this order. A key given twice keeps its last record.
    pub fn from_records(records: impl IntoIterator<Item = T>) -> Self
    where
        T: Keyed,
    {
        let table = Self::new();
        {
            let mut state = table.state.lock().unwrap_or_else(PoisonError::into_inner);
            for record in records {
                upsert(&mut state.1, record);
            }
        }
        table
    }
}

fn upsert<T: Keyed>(records: &mut Vec<T>, record: T) {
    match records.iter().position(|had| had.key() == record.key()) {
        Some(at) => records[at] = record,
        None => records.push(record),
    }
}

impl<T: Keyed + Clone + Send> Table<T> for MemoryTable<T> {
    fn load(&self) -> Result<Snapshot<T>, SourceError> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Snapshot::new(Revision::new(state.0), state.1.clone()))
    }

    fn changes_since(&self, since: Revision) -> Result<Option<Snapshot<T>>, SourceError> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(
            (state.0 != since.get())
                .then(|| Snapshot::new(Revision::new(state.0), state.1.clone())),
        )
    }

    fn put(&self, record: T) -> Result<(), SourceError> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        upsert(&mut state.1, record);
        state.0 += 1;
        Ok(())
    }

    fn update(&self, make: &mut Update<'_, T>) -> Result<(), SourceError> {
        // The table stays locked from the read to the write, so two updates never both
        // decide from the same records.
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(record) = make(&state.1)? {
            upsert(&mut state.1, record);
            state.0 += 1;
        }
        Ok(())
    }

    fn mutate(&self, make: &mut Mutate<'_, T>) -> Result<(), SourceError> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let change = make(&state.1)?;
        if change.is_empty() {
            return Ok(());
        }
        let mut changed = false;
        if !change.remove.is_empty() {
            let before = state.1.len();
            state
                .1
                .retain(|record| !change.remove.iter().any(|key| key == record.key().as_ref()));
            if state.1.len() < before {
                changed = true;
            }
        }
        for record in change.put {
            upsert(&mut state.1, record);
            changed = true;
        }
        if changed {
            state.0 += 1;
        }
        Ok(())
    }

    fn get(&self, key: &str) -> Result<Option<T>, SourceError>
    where
        T: Keyed,
    {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(state.1.iter().find(|record| record.key() == key).cloned())
    }

    fn update_one(&self, key: &str, make: &mut UpdateOne<'_, T>) -> Result<(), SourceError>
    where
        T: Keyed,
    {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let current = state.1.iter().find(|record| record.key() == key);
        if let Some(record) = make(current)? {
            upsert(&mut state.1, record);
            state.0 += 1;
        }
        Ok(())
    }

    fn replace(&self, record: T) -> Result<(), SourceError> {
        self.put(record)
    }

    fn remove(&self, key: &str) -> Result<bool, SourceError> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let before = state.1.len();
        state.1.retain(|record| record.key() != key);
        let removed = state.1.len() < before;
        if removed {
            state.0 += 1;
        }
        Ok(removed)
    }

    fn remove_where(&self, condition: &mut dyn FnMut(&T) -> bool) -> Result<usize, SourceError> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let before = state.1.len();
        state.1.retain(|record| !condition(record));
        let removed = before - state.1.len();
        if removed > 0 {
            state.0 += 1;
        }
        Ok(removed)
    }

    fn of_account(&self, account: &str) -> Result<Vec<T>, SourceError> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(state
            .1
            .iter()
            .filter(|record| record.account().as_deref() == Some(account))
            .cloned()
            .collect())
    }

    fn remove_account(&self, account: &str) -> Result<usize, SourceError> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let before = state.1.len();
        state
            .1
            .retain(|record| record.account().as_deref() != Some(account));
        let removed = before - state.1.len();
        if removed > 0 {
            state.0 += 1;
        }
        Ok(removed)
    }
}

/// A table with its latest [`Snapshot`] cached, refreshed through
/// [`Table::changes_since`] on every use, so a write by anyone else is seen without
/// reopening.
///
/// Every snapshot is judged: with [`checked`](Reloading::checked) a record that fails is set aside
/// and closes its own account alone; with [`new`](Reloading::new) it is an error for them all. A
/// table that has become unreadable is an error, never a stale answer.
pub struct Reloading<T> {
    table: Arc<dyn Table<T>>,
    checks: Checks<T>,
    latest: Mutex<Latest<T>>,
}

/// The records as they were last read, judged.
struct Latest<T> {
    revision: Revision,
    readable: Vec<T>,
    /// The keys the table itself could not read.
    lost: Vec<String>,
    /// Those, and the keys of the records set aside.
    unreadable: Vec<String>,
    set_aside: Vec<SetAside<T>>,
}

impl<T> Latest<T> {
    fn records(&self) -> Records<'_, T> {
        Records {
            readable: &self.readable,
            unreadable: &self.unreadable,
            set_aside: &self.set_aside,
        }
    }
}

impl<T: Clone> Sorted<'_, T> {
    fn records(&self) -> Records<'_, T> {
        Records {
            readable: &self.readable,
            unreadable: &self.unreadable,
            set_aside: &self.set_aside,
        }
    }
}

impl<T> fmt::Debug for Reloading<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Reloading").finish_non_exhaustive()
    }
}

impl<T: Keyed + Clone> Reloading<T> {
    /// Loads `table` once, checking all its records together with `validate`: a table where one is
    /// wrong is refused whole, now and at any later read. A provider of accounts uses
    /// [`checked`](Reloading::checked) instead.
    ///
    /// # Errors
    ///
    /// Returns an error when the table cannot be loaded or `validate` refuses it.
    pub fn new(
        table: Arc<dyn Table<T>>,
        validate: impl Fn(&[T]) -> Result<(), SourceError> + Send + Sync + 'static,
    ) -> Result<Self, SourceError> {
        Self::judged(table, Checks::Whole(Box::new(validate)))
    }

    /// Loads `table` once, judging each record by `checks`, now and at any later read. One that
    /// fails is set aside: its key joins [`Records::unreadable`], so asking for it is
    /// [`SourceError::Unreadable`] and writing over it is refused, while the other records are read
    /// and written as if it were right.
    ///
    /// What is written is judged as strictly as ever, beside every record held, those set aside
    /// too. [`remove`](Reloading::remove) and [`replace`](Reloading::replace) are the ways out.
    ///
    /// # Errors
    ///
    /// Returns an error when the table cannot be loaded or holds too many records.
    pub fn checked(table: Arc<dyn Table<T>>, checks: RecordChecks<T>) -> Result<Self, SourceError> {
        Self::judged(table, Checks::Each(checks))
    }

    fn judged(table: Arc<dyn Table<T>>, checks: Checks<T>) -> Result<Self, SourceError> {
        let latest = Self::sorted(&checks, table.load()?)?;
        Ok(Self {
            table,
            checks,
            latest: Mutex::new(latest),
        })
    }

    fn sorted(checks: &Checks<T>, snapshot: Snapshot<T>) -> Result<Latest<T>, SourceError> {
        let sorted = checks.sort(Cow::Owned(snapshot.records), &snapshot.unreadable)?;
        Ok(Latest {
            revision: snapshot.revision,
            readable: sorted.readable.into_owned(),
            lost: snapshot.unreadable,
            unreadable: sorted.unreadable,
            set_aside: sorted.set_aside,
        })
    }

    /// Runs `read` over the current records: those that can be used, and the keys of those that
    /// cannot ([`Records`]), as the snapshot holds them for as long as it is current.
    ///
    /// # Errors
    ///
    /// Returns an error when the table changed and can no longer be read or is invalid, or
    /// what `read` returns.
    pub fn read<R>(
        &self,
        read: impl FnOnce(Records<'_, T>) -> Result<R, SourceError>,
    ) -> Result<R, SourceError> {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        self.refresh(&mut latest)?;
        read(latest.records())
    }

    /// Makes one record from the current ones and puts it, or puts nothing when `make`
    /// refuses or the records with it would be invalid.
    ///
    /// `make` is given the records the table read for this update (a file table reads them
    /// under its lock), judged, and the keys the latest snapshot could not read, so a name held by
    /// an unreadable record is [`SourceError::Unreadable`] through [`Records::key`]. Nothing is
    /// written over an unreadable record, whether or not `make` asked for it.
    ///
    /// # Errors
    ///
    /// Returns an error when the table cannot be read, `make` refuses, the record it made is
    /// invalid or its key is an unreadable record's, or the table refuses the put
    /// ([`SourceError::ReadOnly`] for a read-only table).
    pub fn put_with<R>(
        &self,
        make: impl FnOnce(Records<'_, T>) -> Result<(T, R), SourceError>,
    ) -> Result<R, SourceError> {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        self.refresh(&mut latest)?;
        let lost = latest.lost.clone();
        let mut make = Some(make);
        let mut made = None;
        // `make` runs against the records the table read for this update (a file table reads
        // them under its lock), not against the last snapshot.
        self.table.update(&mut |records| {
            let held = self.checks.sort(Cow::Borrowed(records), &lost)?;
            let Some(make) = make.take() else {
                return Err(SourceError::invalid("the table asked twice"));
            };
            let (record, result) = make(held.records())?;
            let mut change = TableChange::put_one(record);
            self.checks.admit(records, &held.unreadable, &change)?;
            made = Some(result);
            Ok(change.put.pop())
        })?;
        self.refresh(&mut latest)?;
        made.ok_or_else(|| SourceError::invalid("the table did not update"))
    }

    /// The record with `key`, read from the table itself and checked alone: neither the
    /// cache nor the other records are touched, so a record that cannot be read or fails its
    /// check is an error for its own key only. Under checks with a value no two records may
    /// [share](RecordChecks::unshared) the others are looked at too, from the cache, brought up to
    /// date first.
    ///
    /// # Errors
    ///
    /// Returns an error when the table or the record cannot be read
    /// ([`SourceError::Unreadable`] for a record held and unreadable or set aside, never `None`),
    /// or `validate` refuses the record.
    pub fn get(&self, key: &str) -> Result<Option<T>, SourceError> {
        if self.checks.needs_others() {
            return self.read(|records| Ok(records.key(key)?.cloned()));
        }
        let found = self.table.get(key)?;
        if let Some(record) = &found {
            self.checks.held(record)?;
        }
        Ok(found)
    }

    /// Like [`put_with`](Reloading::put_with), for the one record with `key`: `make` is
    /// given it (or `None`) as the table reads it under its lock, and returns the record to
    /// put (`None` puts nothing) and a result. Only that record is read and checked, so
    /// one that cannot be read is an error for its own key only, and the cost does not
    /// grow with the table; which values it may not share is looked at first, as
    /// [`get`](Reloading::get) does. The record put is checked by itself alone, so `make` leaves
    /// those values as they are.
    ///
    /// # Errors
    ///
    /// Returns an error when the table or the record cannot be read, `make` refuses, the
    /// record or the result is invalid or has another key, or the table refuses the put.
    pub fn update_one<R>(
        &self,
        key: &str,
        make: impl FnOnce(Option<&T>) -> Result<(Option<T>, R), SourceError>,
    ) -> Result<R, SourceError> {
        if self.checks.needs_others() {
            self.read(|records| records.key(key).map(drop))?;
        }
        let mut make = Some(make);
        let mut made = None;
        self.table.update_one(key, &mut |current| {
            if let Some(current) = current {
                self.checks.held(current)?;
            }
            let Some(make) = make.take() else {
                return Err(SourceError::invalid("the table asked twice"));
            };
            let (record, result) = make(current)?;
            if let Some(record) = &record {
                if record.key() != key {
                    return Err(SourceError::invalid("the record is not the one asked for"));
                }
                self.checks.written(record)?;
            }
            made = Some(result);
            Ok(record)
        })?;
        made.ok_or_else(|| SourceError::invalid("the table did not update"))
    }

    /// Runs a multi-record change (`remove` and `put`) in one write under the table's lock,
    /// checking what is put, beside the records there would be, before anything is written.
    ///
    /// # Errors
    ///
    /// As [`put_with`](Reloading::put_with).
    pub fn change_with<R>(
        &self,
        make: impl FnOnce(Records<'_, T>) -> Result<(TableChange<T>, R), SourceError>,
    ) -> Result<R, SourceError> {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        self.refresh(&mut latest)?;
        let lost = latest.lost.clone();
        let mut make = Some(make);
        let mut made = None;
        self.table.mutate(&mut |records| {
            let held = self.checks.sort(Cow::Borrowed(records), &lost)?;
            let Some(make) = make.take() else {
                return Err(SourceError::invalid("the table asked twice"));
            };
            let (change, result) = make(held.records())?;
            if !change.is_empty() {
                self.checks.admit(records, &held.unreadable, &change)?;
            }
            made = Some(result);
            Ok(change)
        })?;
        self.refresh(&mut latest)?;
        made.ok_or_else(|| SourceError::invalid("the table did not update"))
    }

    /// Puts `record` in place of whatever is held under its key, readable or not
    /// ([`Table::replace`]), checked by itself alone.
    ///
    /// # Errors
    ///
    /// Returns an error when the record is invalid or the table refuses the write.
    pub fn replace(&self, record: T) -> Result<(), SourceError> {
        self.checks.written(&record)?;
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        self.table.replace(record)?;
        self.refresh(&mut latest)
    }

    /// Removes the record with `key`, readable or not, and every one of them when several have it;
    /// `true` when there was one.
    ///
    /// # Errors
    ///
    /// Returns an error when the table cannot be read or refuses the removal.
    pub fn remove(&self, key: &str) -> Result<bool, SourceError> {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        self.refresh(&mut latest)?;
        let removed = self.table.remove(key)?;
        self.refresh(&mut latest)?;
        Ok(removed)
    }

    fn refresh(&self, latest: &mut Latest<T>) -> Result<(), SourceError> {
        if let Some(newer) = self.table.changes_since(latest.revision)? {
            *latest = Self::sorted(&self.checks, newer)?;
        }
        Ok(())
    }
}

/// Whether `value` may be a record's field: not empty, at most `max_bytes` long, and free of
/// control characters (which would let a field forge a line in a log or a file).
pub fn check_field(value: &str, max_bytes: usize) -> bool {
    !value.is_empty() && value.len() <= max_bytes && !value.chars().any(char::is_control)
}

/// Now, in whole seconds since the Unix epoch, as records stamp `made_unix` and compare
/// `expires_unix`; `0` on a clock set before 1970.
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_secs()).ok())
        .unwrap_or_default()
}

/// Whether a put meant as `intent` may go on, the account it names being `held` or not:
/// [`SourceError::Taken`] for [`PutIntent::Create`] of a held one, [`SourceError::Missing`] for
/// [`PutIntent::Change`] of none. A provider calls it where it reads the account under the
/// table's lock, so the answer holds for the write.
///
/// # Errors
///
/// As above.
pub fn check_intent(intent: Option<PutIntent>, held: bool) -> Result<(), SourceError> {
    match (intent, held) {
        (Some(PutIntent::Create), true) => Err(SourceError::Taken),
        (Some(PutIntent::Change), false) => Err(SourceError::Missing),
        _ => Ok(()),
    }
}

/// Which of the three operations an [`AccountPut`] asks of a provider that keeps owners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PutKind {
    /// Brings a credential, or begins/confirms one.
    Enrol,
    /// Takes away or changes (`remove:`, `label:`, `disabled`, `groups`, `reset`, `unlock`).
    Change,
    /// Writes `owner` into an unowned record, and nothing else.
    Claim,
}

/// Refuses `owner`, `only` and `claim` as unsupported on providers that keep no owner.
///
/// # Errors
///
/// `GUATIAO_ERR_UNSUPPORTED` when any of the three is set.
pub fn refuse_owner(account: &AccountPut) -> Result<(), ProviderError> {
    if account.owner.is_some() || account.only || account.claim {
        return Err(ProviderError::unsupported("this provider keeps no owner"));
    }
    Ok(())
}

/// Checks `owner`, `only` and `claim` on `account` for `kind` before reading or writing the
/// table.
///
/// # Errors
///
/// `GUATIAO_ERR_BAD_VALUE` when `owner` is empty or holds control characters (including NUL) or
/// exceeds `max_owner_bytes`, when `claim` lacks `owner` or carries another field, or when
/// `only` is set on a [`PutKind::Change`].
pub fn check_put(
    account: &AccountPut,
    kind: PutKind,
    max_owner_bytes: usize,
) -> Result<(), ProviderError> {
    if let Some(owner) = &account.owner
        && !check_field(owner, max_owner_bytes)
    {
        return Err(ProviderError::bad_value(
            "an owner must be non-empty and hold no control characters",
        ));
    }
    match kind {
        PutKind::Claim => {
            if account.owner.is_none() {
                return Err(ProviderError::bad_value("claim needs an owner"));
            }
            if account.secret.is_some()
                || account.groups.is_some()
                || account.disabled.is_some()
                || account.expires_unix.is_some()
                || account.display_name.is_some()
                || account.proved_current
                || account.reset
                || account.unlock
                || account.only
            {
                return Err(ProviderError::bad_value("claim takes no other field"));
            }
        }
        PutKind::Change if account.only => {
            return Err(ProviderError::bad_value("only applies only when enrolling"));
        }
        PutKind::Enrol | PutKind::Change => {}
    }
    Ok(())
}

/// Claims an unowned record at `account.name` for `account.owner`, leaving an owned record of
/// the same owner untouched and refusing another owner's with [`SourceError::Others`].
///
/// # Errors
///
/// [`SourceError::Missing`] when no record has that name, [`SourceError::Taken`] for
/// `PutIntent::Create`, [`SourceError::Others`] when another owner holds it, or
/// [`SourceError::Unreadable`] when that key cannot be read.
pub fn claim_record<T: Keyed + Clone>(
    records: Records<'_, T>,
    account: &AccountPut,
    owner_of: impl Fn(&T) -> Option<&str>,
    set_owner: impl FnOnce(&mut T, String),
) -> Result<TableChange<T>, SourceError> {
    let Some(owner) = account.owner.as_deref() else {
        return Err(SourceError::invalid("claim needs an owner"));
    };
    let existing = records.key(&account.name)?;
    check_intent(account.intent, existing.is_some())?;
    let Some(existing) = existing else {
        return Err(SourceError::Missing);
    };
    match owner_of(existing) {
        None => {
            let mut next = existing.clone();
            set_owner(&mut next, owner.to_owned());
            Ok(TableChange::put_one(next))
        }
        Some(held) if held == owner => Ok(TableChange::none()),
        Some(_) => Err(SourceError::Others),
    }
}

/// Finds the record at `account.name` for a [`PutKind::Change`], checking `intent` and, when
/// `account.owner` is set, refusing any record that is not theirs with
/// [`SourceError::Missing`]. Without an `owner`, any record under `name` matches.
///
/// # Errors
///
/// [`SourceError::Missing`], [`SourceError::Taken`], or [`SourceError::Unreadable`].
pub fn change_record<'a, T: Keyed>(
    records: Records<'a, T>,
    account: &AccountPut,
    owner_of: impl Fn(&T) -> Option<&str>,
) -> Result<&'a T, SourceError> {
    let existing = records.key(&account.name)?;
    check_intent(account.intent, existing.is_some())?;
    let Some(existing) = existing else {
        return Err(SourceError::Missing);
    };
    if let Some(want) = account.owner.as_deref()
        && owner_of(existing) != Some(want)
    {
        return Err(SourceError::Missing);
    }
    Ok(existing)
}

/// What an enrolment into `records` acts on, resolved by `name` and `owner`.
#[derive(Debug)]
pub enum EnrolTarget<'a, T> {
    /// Make a fresh record under `account.name`, replacing any gone owner's record at that
    /// name whole.
    Fresh,
    /// Update `record` (at `account.name` or moved from an old name) and remove `remove` (old
    /// name(s) of the same owner) in the same write.
    Existing {
        /// The owner's existing record (or the unowned record when enrolling without an owner).
        record: &'a T,
        /// Keys of records belonging to this owner under other names to remove in the same
        /// write.
        remove: Vec<String>,
    },
}

/// Resolves which record an enrolment acts on under `name` and `owner`, enforcing the shared
/// owner, unowned, disabled and intent rules.
///
/// # Errors
///
/// [`SourceError::Taken`], [`SourceError::Missing`], [`SourceError::Unowned`],
/// [`SourceError::Disabled`], or [`SourceError::Unreadable`].
pub fn plan_enrol<'a, T: Keyed>(
    records: Records<'a, T>,
    account: &AccountPut,
    owner_of: impl Fn(&T) -> Option<&str>,
    is_disabled: impl Fn(&T) -> bool,
) -> Result<EnrolTarget<'a, T>, SourceError> {
    let at_name = records.key(&account.name)?;
    let Some(owner) = account.owner.as_deref() else {
        check_intent(account.intent, at_name.is_some())?;
        return match at_name {
            None => Ok(EnrolTarget::Fresh),
            Some(record) => {
                if owner_of(record).is_some() {
                    return Err(SourceError::Unowned);
                }
                if is_disabled(record) {
                    return Err(SourceError::Disabled);
                }
                Ok(EnrolTarget::Existing {
                    record,
                    remove: Vec::new(),
                })
            }
        };
    };
    if let Some(record) = at_name {
        match owner_of(record) {
            None => {
                check_intent(account.intent, true)?;
                return Err(SourceError::Unowned);
            }
            Some(held) if held == owner => {
                check_intent(account.intent, true)?;
                if is_disabled(record) {
                    return Err(SourceError::Disabled);
                }
                let remove = if account.only {
                    // Another record of theirs may hold a credential that `only` takes away.
                    if records
                        .set_aside()
                        .iter()
                        .any(|aside| owner_of(&aside.record) == Some(owner))
                    {
                        return Err(SourceError::Unreadable);
                    }
                    records
                        .readable()
                        .iter()
                        .filter(|other| {
                            other.key() != account.name && owner_of(other) == Some(owner)
                        })
                        .map(|other| other.key().into_owned())
                        .collect()
                } else {
                    Vec::new()
                };
                return Ok(EnrolTarget::Existing { record, remove });
            }
            Some(_) => {
                if account.intent == Some(PutIntent::Create) {
                    return Err(SourceError::Taken);
                }
            }
        }
    }
    // Not at `name` for this owner (absent or held by a gone owner): look for their record
    // under another name. `find` answers `Unreadable` when any kept record cannot be read.
    let renamed =
        records.find(|other| other.key() != account.name && owner_of(other) == Some(owner))?;
    if let Some(old) = renamed {
        if is_disabled(old) {
            return Err(SourceError::Disabled);
        }
        let mut remove = vec![old.key().into_owned()];
        if account.only {
            for extra in records.readable() {
                let key = extra.key();
                if key != account.name && key != old.key() && owner_of(extra) == Some(owner) {
                    remove.push(key.into_owned());
                }
            }
        }
        return Ok(EnrolTarget::Existing {
            record: old,
            remove,
        });
    }
    check_intent(account.intent, false)?;
    Ok(EnrolTarget::Fresh)
}

/// Checks that no key is used twice and that there are at most `max` records. A provider's
/// own validation calls this first.
///
/// # Errors
///
/// [`SourceError::Invalid`] naming which bound was broken, never the key.
pub fn check_keys<T: Keyed>(records: &[T], max: usize) -> Result<(), SourceError> {
    if records.len() > max {
        return Err(SourceError::invalid("the table holds too many records"));
    }
    let mut seen = BTreeSet::new();
    if records.iter().any(|record| !seen.insert(record.key())) {
        return Err(SourceError::invalid("a record is duplicated"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Name(String);

    impl Keyed for Name {
        fn key(&self) -> Cow<'_, str> {
            Cow::Borrowed(&self.0)
        }
    }

    fn name(text: &str) -> Name {
        Name(text.to_owned())
    }

    fn few(records: &[Name]) -> Result<(), SourceError> {
        check_keys(records, 2)
    }

    #[test]
    fn a_memory_table_counts_its_changes_and_reports_them() {
        let table = MemoryTable::from_records([name("a"), name("a"), name("b")]);
        let first = table.load().unwrap();
        assert_eq!(first.records, [name("a"), name("b")]);
        assert_eq!(table.changes_since(first.revision), Ok(None));
        table.put(name("c")).unwrap();
        let second = table.changes_since(first.revision).unwrap().unwrap();
        assert_eq!(second.records.len(), 3);
        assert_ne!(second.revision, first.revision);
        assert!(table.remove("c").unwrap());
        assert!(!table.remove("c").unwrap());
        // Removing nothing is not a change.
        let third = table.load().unwrap();
        assert!(!table.remove("missing").unwrap());
        assert_eq!(table.changes_since(third.revision), Ok(None));
    }

    #[test]
    fn a_table_that_implements_only_load_is_read_only() {
        struct Fixed;
        impl Table<Name> for Fixed {
            fn load(&self) -> Result<Snapshot<Name>, SourceError> {
                Ok(Snapshot::new(Revision::new(7), vec![name("a")]))
            }
        }
        assert_eq!(Fixed.changes_since(Revision::new(7)), Ok(None));
        assert!(Fixed.changes_since(Revision::new(1)).unwrap().is_some());
        assert_eq!(Fixed.put(name("b")), Err(SourceError::ReadOnly));
        assert_eq!(Fixed.remove("a"), Err(SourceError::ReadOnly));
        let reloading = Reloading::new(Arc::new(Fixed), few).unwrap();
        assert_eq!(
            reloading
                .read(|records| Ok(records.readable().len()))
                .unwrap(),
            1
        );
        assert_eq!(
            reloading.put_with(|_| Ok((name("b"), ()))),
            Err(SourceError::ReadOnly)
        );
    }

    #[test]
    fn reloading_sees_writes_made_through_another_handle() {
        let table = Arc::new(MemoryTable::<Name>::new());
        let one = Reloading::new(table.clone(), few).unwrap();
        let other = Reloading::new(table, few).unwrap();
        assert_eq!(one.read(|records| Ok(records.readable().len())).unwrap(), 0);
        other.put_with(|_| Ok((name("a"), ()))).unwrap();
        assert_eq!(one.read(|records| Ok(records.readable().len())).unwrap(), 1);
        assert!(one.remove("a").unwrap());
        assert_eq!(
            other.read(|records| Ok(records.readable().len())).unwrap(),
            0
        );
    }

    #[test]
    fn a_refused_put_leaves_the_table_alone() {
        let table = Arc::new(MemoryTable::<Name>::new());
        let reloading = Reloading::new(table.clone(), few).unwrap();
        for text in ["a", "b"] {
            reloading.put_with(|_| Ok((name(text), ()))).unwrap();
        }
        // Over the bound, and refused by the maker.
        assert!(reloading.put_with(|_| Ok((name("c"), ()))).is_err());
        assert!(
            reloading
                .put_with(|_| Err::<(Name, ()), _>(SourceError::invalid("no")))
                .is_err()
        );
        assert_eq!(table.load().unwrap().records.len(), 2);
        // Replacing is not growing.
        reloading.put_with(|_| Ok((name("a"), ()))).unwrap();
    }

    #[test]
    fn a_table_that_goes_bad_is_an_error_not_a_stale_answer() {
        struct Flaky(AtomicUsize);
        impl Table<Name> for Flaky {
            fn load(&self) -> Result<Snapshot<Name>, SourceError> {
                match self.0.fetch_add(1, Ordering::SeqCst) {
                    0 => Ok(Snapshot::new(Revision::new(1), vec![name("a")])),
                    1 => Err(SourceError::unavailable("gone")),
                    _ => Ok(Snapshot::new(Revision::new(3), vec![name("a"), name("a")])),
                }
            }
        }
        let reloading = Reloading::new(Arc::new(Flaky(AtomicUsize::new(0))), few).unwrap();
        assert!(matches!(
            reloading.read(|_| Ok(())),
            Err(SourceError::Unavailable(_))
        ));
        assert!(matches!(
            reloading.read(|_| Ok(())),
            Err(SourceError::Invalid(_))
        ));
    }

    #[test]
    fn a_table_error_becomes_the_status_a_host_acts_on() {
        use coqui_access::guatiao::Status;

        let read_only = SourceError::ReadOnly;
        let invalid = SourceError::invalid("a record is duplicated");
        let gone = SourceError::unavailable("file cannot be read");
        for error in [&read_only, &invalid, &gone] {
            let read = error.reading("account table");
            assert_eq!(read.status, Status::GUATIAO_ERR_INTERNAL);
            assert_eq!(&*read.message, format!("account table: {error}"));
        }
        assert_eq!(
            read_only.writing("t").status,
            Status::GUATIAO_ERR_UNSUPPORTED
        );
        assert_eq!(invalid.writing("t").status, Status::GUATIAO_ERR_BAD_VALUE);
        assert_eq!(gone.writing("t").status, Status::GUATIAO_ERR_INTERNAL);
        assert_eq!(&*invalid.writing("t").message, "t: a record is duplicated");
    }

    #[test]
    fn put_new_adds_a_new_key_and_never_replaces_a_held_one() {
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct Held(&'static str, u8);
        impl Keyed for Held {
            fn key(&self) -> Cow<'_, str> {
                Cow::Borrowed(self.0)
            }
        }
        let table = MemoryTable::from_records([Held("a", 1)]);
        assert_eq!(table.put_new(Held("a", 2)), Err(SourceError::Taken));
        assert_eq!(table.get("a").unwrap(), Some(Held("a", 1)));
        let before = table.load().unwrap().revision;
        table.put_new(Held("b", 1)).unwrap();
        assert_eq!(table.get("b").unwrap(), Some(Held("b", 1)));
        assert_ne!(table.load().unwrap().revision, before);

        // The default, through `update` and `put`, refuses the same way.
        struct Plain(MemoryTable<Held>);
        impl Table<Held> for Plain {
            fn load(&self) -> Result<Snapshot<Held>, SourceError> {
                self.0.load()
            }
            fn put(&self, record: Held) -> Result<(), SourceError> {
                self.0.put(record)
            }
        }
        let plain = Plain(MemoryTable::from_records([Held("a", 1)]));
        assert_eq!(plain.put_new(Held("a", 2)), Err(SourceError::Taken));
        plain.put_new(Held("c", 3)).unwrap();
        assert_eq!(plain.load().unwrap().records.len(), 2);
    }

    #[test]
    fn a_taken_key_and_a_missing_record_are_the_refusals_a_host_acts_on() {
        use coqui_access::guatiao::Status;

        let taken = SourceError::Taken.writing("key table");
        assert!(coqui_access::error::is_taken(&taken));
        let missing = SourceError::Missing.writing("key table");
        assert_eq!(missing.status, Status::GUATIAO_ERR_NOT_FOUND);
        assert_eq!(
            SourceError::Taken.reading("t").status,
            Status::GUATIAO_ERR_INTERNAL
        );
        assert_eq!(
            SourceError::Missing.reading("t").status,
            Status::GUATIAO_ERR_INTERNAL
        );
    }

    #[test]
    fn a_field_is_bounded_non_empty_and_has_no_control_characters() {
        assert!(check_field("alice", 5));
        assert!(!check_field("alice", 4));
        assert!(!check_field("", 5));
        assert!(!check_field("a\nb", 5));
        assert!(!check_field("a\u{7f}", 5));
        assert!(check_field("é", 2));
        assert!(unix_now() > 1_700_000_000);
    }

    #[test]
    fn a_table_invalid_at_the_start_is_not_opened() {
        let table = Arc::new(MemoryTable::from_records([name("a"), name("b"), name("c")]));
        assert!(Reloading::new(table, few).is_err());
    }

    #[test]
    fn one_record_is_read_and_updated_by_its_key() {
        let table = MemoryTable::from_records([name("a"), name("b")]);
        assert_eq!(table.get("b").unwrap(), Some(name("b")));
        assert_eq!(table.get("z").unwrap(), None);
        let mut seen = Vec::new();
        table
            .update_one("a", &mut |current| {
                seen.push(current.cloned());
                Ok(Some(name("a")))
            })
            .unwrap();
        assert_eq!(seen, [Some(name("a"))]);
        assert_eq!(table.load().unwrap().revision, Revision::new(1));
    }

    #[test]
    fn the_defaults_find_one_record_through_load_and_update() {
        struct Plain(MemoryTable<Name>);
        impl Table<Name> for Plain {
            fn load(&self) -> Result<Snapshot<Name>, SourceError> {
                self.0.load()
            }
            fn put(&self, record: Name) -> Result<(), SourceError> {
                self.0.put(record)
            }
        }
        let table = Plain(MemoryTable::from_records([name("a"), name("b")]));
        assert_eq!(table.get("a").unwrap(), Some(name("a")));
        let mut seen = None;
        table
            .update_one("b", &mut |current| {
                seen = Some(current.cloned());
                Ok(Some(name("b")))
            })
            .unwrap();
        assert_eq!(seen, Some(Some(name("b"))));
    }

    #[test]
    fn remove_where_takes_every_match_in_one_change_or_one_remove_apiece() {
        let table = MemoryTable::from_records([name("a1"), name("b"), name("a2")]);
        let before = table.load().unwrap().revision;
        let removed = table
            .remove_where(&mut |record| record.0.starts_with('a'))
            .unwrap();
        assert_eq!(removed, 2);
        let after = table.load().unwrap();
        assert_eq!(after.records, [name("b")]);
        assert_eq!(after.revision.get(), before.get() + 1, "one change");
        assert_eq!(table.remove_where(&mut |_| false).unwrap(), 0);
        assert_eq!(table.load().unwrap().revision, after.revision);

        // The default removes through `remove`; with nothing matching it writes nothing.
        struct Removing(MemoryTable<Name>, AtomicUsize);
        impl Table<Name> for Removing {
            fn load(&self) -> Result<Snapshot<Name>, SourceError> {
                self.0.load()
            }
            fn remove(&self, key: &str) -> Result<bool, SourceError> {
                self.1.fetch_add(1, Ordering::SeqCst);
                self.0.remove(key)
            }
        }
        let table = Removing(
            MemoryTable::from_records([name("a1"), name("b"), name("a2")]),
            AtomicUsize::new(0),
        );
        assert_eq!(
            table.remove_where(&mut |record| record.0 == "c").unwrap(),
            0
        );
        assert_eq!(table.1.load(Ordering::SeqCst), 0);
        let removed = table
            .remove_where(&mut |record| record.0.starts_with('a'))
            .unwrap();
        assert_eq!((removed, table.1.load(Ordering::SeqCst)), (2, 2));
        assert_eq!(table.load().unwrap().records, [name("b")]);
    }

    #[test]
    fn reloading_checks_only_the_one_record_it_reads() {
        let table = Arc::new(MemoryTable::from_records([name("a"), name("b")]));
        let reloading = Reloading::new(table.clone(), |records| {
            if records.iter().any(|record| record.0 == "bad") {
                Err(SourceError::invalid("a record is invalid"))
            } else {
                Ok(())
            }
        })
        .unwrap();
        table.put(name("bad")).unwrap();
        assert!(reloading.read(|_| Ok(())).is_err());
        assert_eq!(reloading.get("a").unwrap(), Some(name("a")));
        assert!(reloading.get("bad").is_err());
        let put = reloading
            .update_one("b", |current| {
                assert_eq!(current, Some(&name("b")));
                Ok((Some(name("b")), 7))
            })
            .unwrap();
        assert_eq!(put, 7);
        assert!(
            reloading
                .update_one("b", |_| Ok((Some(name("other")), ())))
                .is_err()
        );
    }

    /// A table holding "a", and "lost", which it cannot read.
    struct Lost(MemoryTable<Name>);

    impl Table<Name> for Lost {
        fn load(&self) -> Result<Snapshot<Name>, SourceError> {
            let mut snapshot = self.0.load()?;
            snapshot.unreadable.push("lost".to_owned());
            Ok(snapshot)
        }

        fn put(&self, record: Name) -> Result<(), SourceError> {
            self.0.put(record)
        }
    }

    #[test]
    fn an_unreadable_record_is_never_an_absence() {
        use coqui_access::guatiao::Status;

        let table = Lost(MemoryTable::from_records([name("a")]));
        assert_eq!(table.get("lost"), Err(SourceError::Unreadable));
        assert_eq!(table.get("a").unwrap(), Some(name("a")));
        assert_eq!(table.get("b").unwrap(), None);
        let reloading = Reloading::new(Arc::new(table), few).unwrap();
        let by_key =
            |key: &'static str| reloading.read(move |records| Ok(records.key(key)?.cloned()));
        assert_eq!(by_key("lost"), Err(SourceError::Unreadable));
        assert_eq!(by_key("a"), Ok(Some(name("a"))));
        assert_eq!(by_key("b"), Ok(None), "no record could be it");
        // By anything but the key: found among those read, else it could be the lost one.
        assert_eq!(
            reloading.read(|records| Ok(records.find(|record| record.0 == "a")?.cloned())),
            Ok(Some(name("a")))
        );
        assert_eq!(
            reloading.read(|records| Ok(records.find(|record| record.0 == "z")?.cloned())),
            Err(SourceError::Unreadable)
        );
        assert_eq!(
            reloading.read(|records| Ok(records.unreadable().to_vec())),
            Ok(vec!["lost".to_owned()])
        );
        // A put that asks after the lost key is refused before anything is written.
        assert_eq!(
            reloading.put_with(|records| {
                records.key("lost")?;
                Ok((name("lost"), ()))
            }),
            Err(SourceError::Unreadable)
        );
        assert_eq!(
            reloading.read(|records| Ok(records.readable().len())),
            Ok(1)
        );
        for answer in [
            SourceError::Unreadable.reading("t"),
            SourceError::Unreadable.writing("t"),
        ] {
            assert_eq!(answer.status, Status::GUATIAO_ERR_INTERNAL);
        }
    }

    #[test]
    fn of_account_and_remove_account_filter_by_account_in_default_and_memory_table() {
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct Item {
            id: &'static str,
            owner: Option<&'static str>,
        }
        impl Keyed for Item {
            fn key(&self) -> Cow<'_, str> {
                Cow::Borrowed(self.id)
            }
            fn account(&self) -> Option<Cow<'_, str>> {
                self.owner.map(Cow::Borrowed)
            }
        }
        let records = [
            Item {
                id: "1",
                owner: Some("alice"),
            },
            Item {
                id: "2",
                owner: Some("bob"),
            },
            Item {
                id: "3",
                owner: None,
            },
            Item {
                id: "4",
                owner: Some("alice"),
            },
        ];

        // Default implementations on a minimal Table.
        struct Plain(MemoryTable<Item>);
        impl Table<Item> for Plain {
            fn load(&self) -> Result<Snapshot<Item>, SourceError> {
                self.0.load()
            }
            fn remove(&self, key: &str) -> Result<bool, SourceError> {
                self.0.remove(key)
            }
        }
        let plain = Plain(MemoryTable::from_records(records.clone()));
        assert_eq!(
            plain.of_account("alice").unwrap(),
            [records[0].clone(), records[3].clone()]
        );
        assert!(plain.of_account("nobody").unwrap().is_empty());
        assert_eq!(plain.remove_account("alice").unwrap(), 2);
        assert_eq!(
            plain.load().unwrap().records,
            [records[1].clone(), records[2].clone()]
        );

        // MemoryTable overrides.
        let mem = MemoryTable::from_records(records.clone());
        let before = mem.load().unwrap().revision;
        assert_eq!(
            mem.of_account("alice").unwrap(),
            [records[0].clone(), records[3].clone()]
        );
        assert_eq!(mem.remove_account("nobody").unwrap(), 0);
        assert_eq!(mem.load().unwrap().revision, before);
        assert_eq!(mem.remove_account("alice").unwrap(), 2);
        let after = mem.load().unwrap();
        assert_ne!(after.revision, before);
        assert_eq!(after.records, [records[1].clone(), records[2].clone()]);
    }

    #[test]
    fn ownership_error_variants_map_to_coqui_access_errors() {
        use coqui_access::error::{
            is_disabled, is_full, is_others, is_taken, is_unowned, is_unreadable,
        };
        assert!(is_taken(&SourceError::Taken.writing("t")));
        assert!(is_others(&SourceError::Others.writing("t")));
        assert!(is_full(&SourceError::Full.writing("t")));
        assert!(is_disabled(&SourceError::Disabled.writing("t")));
        assert!(is_unowned(&SourceError::Unowned.writing("t")));
        assert!(is_unreadable(&SourceError::Unreadable.writing("t")));
        assert!(is_unreadable(&SourceError::Unreadable.reading("t")));
    }

    #[test]
    fn mutate_and_change_with_apply_removes_and_puts_in_one_write() {
        let table = Arc::new(MemoryTable::from_records([name("a"), name("b")]));
        let reloading = Reloading::new(table.clone(), |records| check_keys(records, 2)).unwrap();
        let before = table.load().unwrap().revision;
        reloading
            .change_with(|_| {
                Ok((
                    TableChange::replace_with(vec!["a".to_owned()], vec![name("c")]),
                    (),
                ))
            })
            .unwrap();
        let after = table.load().unwrap();
        assert_eq!(after.records, [name("b"), name("c")]);
        assert_eq!(after.revision.get(), before.get() + 1, "one write");

        // Validation failure leaves the table untouched.
        assert!(
            reloading
                .change_with(|_| Ok((TableChange::replace_with(vec![], vec![name("d")]), ())))
                .is_err()
        );
        assert_eq!(table.load().unwrap().records, [name("b"), name("c")]);
        assert_eq!(table.load().unwrap().revision, after.revision);
    }

    #[test]
    fn a_change_of_one_record_is_decided_inside_the_tables_own_update() {
        // A table of a host's that locks in `update` alone; what it loads may be old by then.
        struct Own(MemoryTable<Name>);
        impl Table<Name> for Own {
            fn load(&self) -> Result<Snapshot<Name>, SourceError> {
                Ok(Snapshot::new(Revision::new(0), Vec::new()))
            }
            fn update(&self, make: &mut Update<'_, Name>) -> Result<(), SourceError> {
                self.0.update(make)
            }
        }
        let own = Own(MemoryTable::from_records([name("a")]));
        let taken = own.mutate(&mut |records| {
            if records.contains(&name("a")) {
                return Err(SourceError::Others);
            }
            Ok(TableChange::put_one(name("b")))
        });
        assert_eq!(taken, Err(SourceError::Others));
        own.mutate(&mut |_| Ok(TableChange::put_one(name("b"))))
            .unwrap();
        assert_eq!(own.0.load().unwrap().records, [name("a"), name("b")]);
    }

    #[test]
    fn shared_owner_helpers_enforce_every_rule() {
        use coqui_access::guatiao::Status;

        #[derive(Debug, Clone, PartialEq, Eq)]
        struct Rec {
            name: String,
            owner: Option<String>,
            disabled: bool,
        }
        impl Keyed for Rec {
            fn key(&self) -> Cow<'_, str> {
                Cow::Borrowed(&self.name)
            }
        }
        let rec = |name: &str, owner: Option<&str>, disabled: bool| Rec {
            name: name.to_owned(),
            owner: owner.map(str::to_owned),
            disabled,
        };
        let put = |name: &str, owner: Option<&str>| AccountPut {
            name: name.to_owned(),
            owner: owner.map(str::to_owned),
            ..AccountPut::default()
        };

        // refuse_owner
        assert!(refuse_owner(&put("a", None)).is_ok());
        for bad in [
            put("a", Some("o1")),
            AccountPut {
                only: true,
                ..put("a", None)
            },
            AccountPut {
                claim: true,
                ..put("a", None)
            },
        ] {
            assert_eq!(
                refuse_owner(&bad).unwrap_err().status,
                Status::GUATIAO_ERR_UNSUPPORTED
            );
        }

        // check_put
        assert_eq!(
            check_put(&put("a", Some("")), PutKind::Enrol, 256)
                .unwrap_err()
                .status,
            Status::GUATIAO_ERR_BAD_VALUE
        );
        assert_eq!(
            check_put(&put("a", Some("a\0b")), PutKind::Enrol, 256)
                .unwrap_err()
                .status,
            Status::GUATIAO_ERR_BAD_VALUE
        );
        assert!(
            check_put(
                &AccountPut {
                    claim: true,
                    ..put("a", None)
                },
                PutKind::Claim,
                256
            )
            .is_err()
        );
        assert!(
            check_put(
                &AccountPut {
                    claim: true,
                    secret: Some("x".to_owned()),
                    ..put("a", Some("o1"))
                },
                PutKind::Claim,
                256
            )
            .is_err()
        );
        assert!(
            check_put(
                &AccountPut {
                    only: true,
                    ..put("a", Some("o1"))
                },
                PutKind::Change,
                256
            )
            .is_err()
        );

        let items = vec![
            rec("unowned", None, false),
            rec("owned", Some("o1"), false),
            rec("off", Some("o2"), true),
        ];
        let records = Records::new(&items, &[]);

        // claim_record: 4 cases
        assert_eq!(
            claim_record(
                records,
                &AccountPut {
                    claim: true,
                    ..put("missing", Some("o1"))
                },
                |r| r.owner.as_deref(),
                |r, o| r.owner = Some(o),
            ),
            Err(SourceError::Missing)
        );
        assert_eq!(
            claim_record(
                records,
                &AccountPut {
                    claim: true,
                    ..put("owned", Some("o1"))
                },
                |r| r.owner.as_deref(),
                |r, o| r.owner = Some(o),
            ),
            Ok(TableChange::none())
        );
        assert_eq!(
            claim_record(
                records,
                &AccountPut {
                    claim: true,
                    ..put("owned", Some("o9"))
                },
                |r| r.owner.as_deref(),
                |r, o| r.owner = Some(o),
            ),
            Err(SourceError::Others)
        );
        assert_eq!(
            claim_record(
                records,
                &AccountPut {
                    claim: true,
                    ..put("unowned", Some("o9"))
                },
                |r| r.owner.as_deref(),
                |r, o| r.owner = Some(o),
            ),
            Ok(TableChange::put_one(rec("unowned", Some("o9"), false)))
        );

        // change_record: owned requires matching owner; None allows admin
        assert_eq!(
            change_record(records, &put("owned", Some("o2")), |r| r.owner.as_deref()),
            Err(SourceError::Missing)
        );
        assert_eq!(
            change_record(records, &put("owned", Some("o1")), |r| r.owner.as_deref()),
            Ok(&items[1])
        );
        assert_eq!(
            change_record(records, &put("owned", None), |r| r.owner.as_deref()),
            Ok(&items[1])
        );

        // plan_enrol
        assert!(matches!(
            plan_enrol(
                records,
                &put("fresh", Some("o9")),
                |r| r.owner.as_deref(),
                |r| r.disabled
            ),
            Ok(EnrolTarget::Fresh)
        ));
        assert!(matches!(
            plan_enrol(
                records,
                &put("renamed", Some("o1")),
                |r| r.owner.as_deref(),
                |r| r.disabled
            ),
            Ok(EnrolTarget::Existing { record, remove }) if record.name == "owned" && remove == ["renamed".replace("renamed", "owned")]
        ));
        assert!(matches!(
            plan_enrol(
                records,
                &put("owned", Some("o9")),
                |r| r.owner.as_deref(),
                |r| r.disabled
            ),
            Ok(EnrolTarget::Fresh)
        ));
        assert_eq!(
            plan_enrol(
                records,
                &put("unowned", Some("o9")),
                |r| r.owner.as_deref(),
                |r| r.disabled
            )
            .unwrap_err(),
            SourceError::Unowned
        );
        assert_eq!(
            plan_enrol(
                records,
                &put("owned", None),
                |r| r.owner.as_deref(),
                |r| r.disabled
            )
            .unwrap_err(),
            SourceError::Unowned
        );
        assert_eq!(
            plan_enrol(
                records,
                &put("off", Some("o2")),
                |r| r.owner.as_deref(),
                |r| r.disabled
            )
            .unwrap_err(),
            SourceError::Disabled
        );
    }
}
