//! Records of every kind in one database, as coqui-db's records keep them: a [`Table`] for each
//! kind over two tables a host adds to its own schema.
//!
//! `access_records` holds `(kind, key) -> record`, the record as a guatiao value, and whose
//! account it is (`account`, indexed); `access_revisions` holds `kind -> revision`. Every change
//! is one write transaction that holds both tables' counters first, so writers in any number of
//! processes queue and never deadlock; a change that leaves a record as it was leaves the
//! revision too. [`DbTable::changes_since`](Table::changes_since) reads the revision alone.
//! [`AccessTables::change`] makes one such transaction of the writes to several kinds.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use coqui_access::guatiao::{FromValue, Schema, ToValue, Value};
use coqui_db::Value as DbValue;
use coqui_db::records::{self, Expr, Filter, Order, Query, RecordSchemaBuilder, RecordTx, Step};

use crate::seal::{SealError, Sealable, Sealer};
use crate::table::{Keyed, Mutate, Revision, Snapshot, SourceError, Table, Update, UpdateOne};

/// One record of one kind, as `access_records` keeps it.
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
struct AccessRow {
    /// The kind: `<product>:<what>`.
    kind: String,
    /// What identifies it among its kind's records.
    key: String,
    /// The record; null when the value written was null.
    #[map(default)]
    record: Value,
    /// Whose it is: the account's name or id, from [`Keyed::account`]. Empty in a row written
    /// before the column was, where the key stands for it.
    account: Option<String>,
}

/// How many changes a kind has seen.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
struct AccessRevision {
    /// The kind.
    kind: String,
    /// Its revision: 0 before its first change.
    revision: i64,
}

/// Whether `text` can be a key or an account: PostgreSQL holds no NUL in a text, so no database
/// here does.
fn storable(text: &str) -> bool {
    !text.contains('\0')
}

/// The names of the two tables in the host's schema.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TableNames {
    /// The records of every kind: `access_records`.
    pub records: String,
    /// Each kind's revision: `access_revisions`.
    pub revisions: String,
}

impl Default for TableNames {
    fn default() -> Self {
        Self {
            records: "access_records".to_owned(),
            revisions: "access_revisions".to_owned(),
        }
    }
}

impl TableNames {
    /// Tables of these names.
    pub fn new(records: impl Into<String>, revisions: impl Into<String>) -> Self {
        Self {
            records: records.into(),
            revisions: revisions.into(),
        }
    }
}

fn records_table(names: &TableNames) -> records::Table<AccessRow> {
    records::Table::new::<AccessRow>(&names.records)
        .key(&["kind", "key"])
        .index(&["account"])
}

fn revisions_table(names: &TableNames) -> records::Table<AccessRevision> {
    records::Table::new::<AccessRevision>(&names.revisions).key(&["kind"])
}

/// How many rows of each kind [`AccessTables::remove_account`] took.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Removed {
    /// Rows taken, by kind; a kind that held none is not here.
    pub kinds: BTreeMap<String, u64>,
}

impl Removed {
    /// Rows taken in all.
    pub fn total(&self) -> u64 {
        self.kinds.values().sum()
    }
}

/// One database's records of every kind and the revision of each. Clones share the store.
#[derive(Clone)]
pub struct AccessTables {
    store: Arc<records::Store>,
    records: records::Table<AccessRow>,
    revisions: records::Table<AccessRevision>,
}

impl fmt::Debug for AccessTables {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AccessTables")
            .field("records", &self.records.name())
            .field("revisions", &self.revisions.name())
            .finish_non_exhaustive()
    }
}

/// Why a write stopped: the database, or the table's own refusal.
enum Stop {
    Database(coqui_db::Error),
    Refused(SourceError),
}

impl From<coqui_db::Error> for Stop {
    fn from(error: coqui_db::Error) -> Self {
        Self::Database(error)
    }
}

impl From<SourceError> for Stop {
    fn from(error: SourceError) -> Self {
        Self::Refused(error)
    }
}

fn unavailable(error: &coqui_db::Error) -> SourceError {
    SourceError::unavailable(format!("the database: {error}"))
}

impl From<Stop> for SourceError {
    fn from(stop: Stop) -> Self {
        match stop {
            Stop::Database(error) => unavailable(&error),
            Stop::Refused(error) => error,
        }
    }
}

fn revision(kept: i64) -> u64 {
    u64::try_from(kept).unwrap_or(0)
}

impl AccessTables {
    /// Adds the two tables to a host's own schema, so they are made and stepped with it.
    pub fn declare(schema: RecordSchemaBuilder, names: &TableNames) -> RecordSchemaBuilder {
        schema
            .table(&records_table(names))
            .table(&revisions_table(names))
    }

    /// The steps that bring tables made before the `account` column was (`(kind, key) ->
    /// record` and `kind -> revision`) to these: the column, empty, and its index, run at
    /// `version` of the host's schema. A row left without an account is taken by its key.
    pub fn step_account(
        schema: RecordSchemaBuilder,
        names: &TableNames,
        version: i64,
    ) -> RecordSchemaBuilder {
        schema
            .step(version, Step::add_column(&names.records, "account"))
            .step(version, Step::add_index(&names.records, &["account"]))
    }

    /// The tables named `names` in `store`, which was opened with a schema
    /// [`declare`](AccessTables::declare) added them to.
    pub fn new(store: Arc<records::Store>, names: TableNames) -> Self {
        Self {
            records: records_table(&names),
            revisions: revisions_table(&names),
            store,
        }
    }

    /// The records of `kind`, `<product>:<what>`, as a [`Table`] of `T`.
    pub fn table<T>(&self, kind: &'static str) -> DbTable<T> {
        DbTable {
            tables: self.clone(),
            kind,
            apart: Vec::new(),
            sealer: None,
            _records: PhantomData,
        }
    }

    /// Changes records of several kinds in one write transaction: what `work` does through the
    /// [`AccessChange`] is committed when it returns `Ok`, and none of it when it returns `Err`.
    /// Each write is checked as the same write through its [`DbTable`] is, and each kind that
    /// changed moves its revision once.
    ///
    /// A refused operation (a key that is [`SourceError::Taken`], say) writes nothing by
    /// itself: `work` that returns its error drops the rest, and `work` that goes on keeps it.
    ///
    /// `work` may run more than once, from the start and with nothing written, when the database
    /// gives a transaction up for another writer. It uses the [`AccessChange`] alone: a table's
    /// own methods are outside this transaction, so a read misses what it wrote and a write
    /// waits for it.
    ///
    /// # Errors
    ///
    /// `work`'s own, and [`SourceError::Unavailable`] when the database cannot be written, also
    /// after a failed statement that `work` went on from. Nothing is written then.
    pub fn change<R>(
        &self,
        mut work: impl FnMut(&mut AccessChange<'_, '_>) -> Result<R, SourceError>,
    ) -> Result<R, SourceError> {
        self.store
            .write(|tx| {
                tx.hold(&[&self.records, &self.revisions])?;
                let mut change = AccessChange {
                    tables: self,
                    tx,
                    changed: BTreeSet::new(),
                };
                let answer = work(&mut change)?;
                let AccessChange { tx, changed, .. } = change;
                for kind in changed {
                    self.bump(tx, kind)?;
                }
                Ok::<_, Stop>(answer)
            })
            .map_err(SourceError::from)
    }

    /// Removes every row of every kind whose account is one of `known_as` (an account's name
    /// and its id), and a row of no account whose key is, in one transaction, and answers how
    /// many of each kind went. Each kind that lost a row moves its revision.
    ///
    /// # Errors
    ///
    /// [`SourceError::Unavailable`] when the database cannot be written; nothing is removed.
    pub fn remove_account(&self, known_as: &[&str]) -> Result<Removed, SourceError> {
        let known_as: Vec<&str> = known_as
            .iter()
            .copied()
            .filter(|name| storable(name))
            .collect();
        if known_as.is_empty() {
            return Ok(Removed::default());
        }
        let whose = Filter::in_list("account", known_as.iter().copied())
            .or(Filter::is_null("account").and(Filter::in_list("key", known_as.iter().copied())));
        let counted = Query::table(&self.records)
            .filter(whose.clone())
            .select([Expr::column("kind"), Expr::count().named("rows")])
            .group_by(&["kind"]);
        self.store
            .write(|tx| {
                tx.hold(&[&self.records, &self.revisions])?;
                let kinds: Vec<(String, i64)> = tx.select(&counted)?;
                if kinds.is_empty() {
                    return Ok::<_, Stop>(Removed::default());
                }
                tx.delete_where(&self.records, &whose)?;
                let mut removed = Removed::default();
                for (kind, rows) in kinds {
                    self.bump(tx, &kind)?;
                    removed.kinds.insert(kind, revision(rows));
                }
                Ok(removed)
            })
            .map_err(SourceError::from)
    }

    fn revision_in(&self, tx: &mut RecordTx<'_>, kind: &str) -> Result<u64, coqui_db::Error> {
        Ok(tx
            .get(&self.revisions, &[DbValue::from(kind)])?
            .map_or(0, |stored| revision(stored.row.revision)))
    }

    /// Moves `kind`'s revision on by one.
    fn bump(&self, tx: &mut RecordTx<'_>, kind: &str) -> Result<(), coqui_db::Error> {
        let next = self.revision_in(tx, kind)?.saturating_add(1);
        tx.put(
            &self.revisions,
            &AccessRevision {
                kind: kind.to_owned(),
                revision: i64::try_from(next).unwrap_or(i64::MAX),
            },
        )?;
        Ok(())
    }

    fn row_in(
        &self,
        tx: &mut RecordTx<'_>,
        kind: &str,
        key: &str,
    ) -> Result<Option<AccessRow>, coqui_db::Error> {
        if !storable(key) {
            return Ok(None);
        }
        Ok(tx
            .get(&self.records, &[DbValue::from(kind), DbValue::from(key)])?
            .map(|stored| stored.row))
    }

    fn rows_in(
        &self,
        tx: &mut RecordTx<'_>,
        kind: &str,
    ) -> Result<Vec<AccessRow>, coqui_db::Error> {
        Ok(tx
            .find(
                &self.records,
                &Filter::eq("kind", kind),
                &Order::by_key(),
                usize::MAX,
            )?
            .into_iter()
            .map(|stored| stored.row)
            .collect())
    }
}

/// The write transaction of [`AccessTables::change`]. Every method takes the [`DbTable`] whose
/// records it is about, which says their kind, what they are sealed with and which kinds they
/// are apart from. The table is one of the same [`AccessTables`], else the answer is
/// [`SourceError::Invalid`].
pub struct AccessChange<'a, 'tx> {
    tables: &'a AccessTables,
    tx: &'a mut RecordTx<'tx>,
    changed: BTreeSet<&'static str>,
}

impl fmt::Debug for AccessChange<'_, '_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AccessChange")
            .field("changed", &self.changed)
            .finish_non_exhaustive()
    }
}

impl AccessChange<'_, '_> {
    fn check_table<T>(&self, table: &DbTable<T>) -> Result<(), SourceError> {
        let same = Arc::ptr_eq(&self.tables.store, &table.tables.store)
            && self.tables.records.name() == table.tables.records.name()
            && self.tables.revisions.name() == table.tables.revisions.name();
        if same {
            Ok(())
        } else {
            Err(SourceError::invalid("that table is of other access tables"))
        }
    }

    /// The record under `key`, what this change wrote included.
    ///
    /// # Errors
    ///
    /// As [`Table::get`] of `table`.
    pub fn get<T>(&mut self, table: &DbTable<T>, key: &str) -> Result<Option<T>, SourceError>
    where
        T: Keyed + ToValue + FromValue + Clone + Send,
    {
        self.check_table(table)?;
        let row = self
            .tables
            .row_in(self.tx, table.kind, key)
            .map_err(|error| unavailable(&error))?;
        match row {
            None => Ok(None),
            Some(row) => match table.read(&row)? {
                Read::Record(record) => Ok(Some(record)),
                Read::Unreadable => Err(SourceError::Unreadable),
            },
        }
    }

    /// Puts `record`, over the one of its key if there is one.
    ///
    /// # Errors
    ///
    /// As [`Table::put`] of `table`.
    pub fn put<T>(&mut self, table: &DbTable<T>, record: &T) -> Result<(), SourceError>
    where
        T: Keyed + ToValue + FromValue + Clone + Send,
    {
        self.write(table, record, false)
    }

    /// Puts `record`, whose key nobody holds.
    ///
    /// # Errors
    ///
    /// As [`Table::put_new`] of `table`: [`SourceError::Taken`] when the key is held.
    pub fn put_new<T>(&mut self, table: &DbTable<T>, record: &T) -> Result<(), SourceError>
    where
        T: Keyed + ToValue + FromValue + Clone + Send,
    {
        self.write(table, record, true)
    }

    /// Removes the record under `key`, one that cannot be read too; whether there was one.
    ///
    /// # Errors
    ///
    /// As [`Table::remove`] of `table`.
    pub fn remove<T>(&mut self, table: &DbTable<T>, key: &str) -> Result<bool, SourceError>
    where
        T: Keyed + ToValue + FromValue + Clone + Send,
    {
        self.check_table(table)?;
        let removed = table
            .remove_in(self.tx, key)
            .map_err(|error| unavailable(&error))?;
        if removed {
            self.changed.insert(table.kind);
        }
        Ok(removed)
    }

    fn write<T>(&mut self, table: &DbTable<T>, record: &T, new: bool) -> Result<(), SourceError>
    where
        T: Keyed + ToValue + FromValue + Clone + Send,
    {
        self.check_table(table)?;
        if table.write_in(self.tx, record, new)? {
            self.changed.insert(table.kind);
        }
        Ok(())
    }
}

type Seal<T> = fn(&Sealer, &str, &mut T) -> Result<(), SealError>;

/// What [`DbTable::sealed`] seals and opens with.
struct Sealing<T> {
    sealer: Arc<Sealer>,
    seal: Seal<T>,
    open: Seal<T>,
}

impl<T> Clone for Sealing<T> {
    fn clone(&self) -> Self {
        Self {
            sealer: self.sealer.clone(),
            seal: self.seal,
            open: self.open,
        }
    }
}

/// The records of one kind in [`AccessTables`]: a [`Table`] of `T`.
///
/// A record that cannot be read or opened is listed in [`Snapshot::unreadable`] and left out
/// of a whole read; a [`get`](Table::get) of its key is [`SourceError::Unreadable`]; it is
/// never written over ([`put_new`](Table::put_new) on its key is [`SourceError::Taken`], `put`
/// and `update_one` [`SourceError::Unreadable`]); `remove` takes it, and
/// [`replace`](Table::replace) puts another in its place.
pub struct DbTable<T> {
    tables: AccessTables,
    kind: &'static str,
    apart: Vec<&'static str>,
    sealer: Option<Sealing<T>>,
    _records: PhantomData<fn() -> T>,
}

impl<T> Clone for DbTable<T> {
    fn clone(&self) -> Self {
        Self {
            tables: self.tables.clone(),
            kind: self.kind,
            apart: self.apart.clone(),
            sealer: self.sealer.clone(),
            _records: PhantomData,
        }
    }
}

impl<T> fmt::Debug for DbTable<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DbTable")
            .field("kind", &self.kind)
            .field("apart", &self.apart)
            .field("sealed", &self.sealer.is_some())
            .finish_non_exhaustive()
    }
}

/// What a row holds for its table.
enum Read<T> {
    Record(T),
    Unreadable,
}

impl<T> DbTable<T> {
    /// The same table, where a key held by one of `kinds` is [`SourceError::Taken`] for a new
    /// record: one name is one account across keys and passwords. The kinds' rows are taken in
    /// one order, so tables apart from each other in both directions never deadlock.
    #[must_use]
    pub fn apart_from(mut self, kinds: &[&'static str]) -> Self {
        self.apart = kinds
            .iter()
            .copied()
            .filter(|kind| *kind != self.kind)
            .collect();
        self.apart.sort_unstable();
        self.apart.dedup();
        self
    }

    /// The same table, its records' secrets sealed by `sealer` for their place (this kind,
    /// the key, the part) before they are written and opened as they are read. A sealer with
    /// no key refuses every read and write: no secret is kept in the clear.
    #[must_use]
    pub fn sealed(mut self, sealer: Arc<Sealer>) -> Self
    where
        T: Sealable,
    {
        self.sealer = Some(Sealing {
            sealer,
            seal: Sealer::seal_record::<T>,
            open: Sealer::open_record::<T>,
        });
        self
    }

    /// The kind this table is of.
    pub fn kind(&self) -> &'static str {
        self.kind
    }
}

impl<T: Keyed + ToValue + FromValue + Clone + Send> DbTable<T> {
    /// A row read as this table's record, opened if sealed.
    fn read(&self, row: &AccessRow) -> Result<Read<T>, SourceError> {
        let Ok(mut record) = T::from_value(&row.record) else {
            return Ok(Read::Unreadable);
        };
        if record.key() != row.key {
            return Ok(Read::Unreadable);
        }
        if let Some(sealing) = &self.sealer {
            match (sealing.open)(&sealing.sealer, self.kind, &mut record) {
                Ok(()) => {}
                Err(SealError::NoKey) => {
                    return Err(SourceError::unavailable("no key opens the sealed records"));
                }
                Err(_) => return Ok(Read::Unreadable),
            }
        }
        Ok(Read::Record(record))
    }

    /// `record` as its row: sealed, and with whose it is.
    fn row(&self, record: &T) -> Result<AccessRow, SourceError> {
        let key = record.key().into_owned();
        let account = record.account().map(std::borrow::Cow::into_owned);
        if !storable(&key) || !account.as_deref().is_none_or(storable) {
            return Err(SourceError::invalid(
                "a record's key and account hold no NUL character",
            ));
        }
        let value = match &self.sealer {
            Some(sealing) => {
                let mut sealed = record.clone();
                (sealing.seal)(&sealing.sealer, self.kind, &mut sealed).map_err(
                    |error| match error {
                        SealError::NoKey => SourceError::unavailable("no key seals the records"),
                        _ => SourceError::invalid("a record could not be sealed"),
                    },
                )?;
                sealed.to_value()
            }
            None => record.to_value(),
        }
        .map_err(|_| SourceError::invalid("a record could not be written"))?;
        Ok(AccessRow {
            kind: self.kind.to_owned(),
            key,
            record: value,
            account,
        })
    }

    /// Removes the row under `key` in `tx`; whether there was one.
    fn remove_in(&self, tx: &mut RecordTx<'_>, key: &str) -> Result<bool, coqui_db::Error> {
        if !storable(key) {
            return Ok(false);
        }
        tx.delete(
            &self.tables.records,
            &[DbValue::from(self.kind), DbValue::from(key)],
        )
    }

    /// Writes `record` in `tx`: refused over an unreadable row, `Taken` for a new key another
    /// kind holds (or any row, when `new`); nothing when it is the row there. Whether it
    /// changed anything.
    fn write_in(&self, tx: &mut RecordTx<'_>, record: &T, new: bool) -> Result<bool, Stop> {
        let key = record.key().into_owned();
        let had = self.tables.row_in(tx, self.kind, &key)?;
        match &had {
            Some(_) if new => return Err(Stop::Refused(SourceError::Taken)),
            Some(row) => {
                if let Read::Unreadable = self.read(row)? {
                    return Err(Stop::Refused(SourceError::Unreadable));
                }
            }
            None => {
                for other in &self.apart {
                    if self.tables.row_in(tx, other, &key)?.is_some() {
                        return Err(Stop::Refused(SourceError::Taken));
                    }
                }
            }
        }
        if let Some(row) = &had
            && let Read::Record(held) = self.read(row)?
            && held.to_value().ok() == record.to_value().ok()
            && row.account == record.account().map(std::borrow::Cow::into_owned)
        {
            return Ok(false);
        }
        let row = self.row(record)?;
        if had.as_ref() == Some(&row) {
            return Ok(false);
        }
        tx.put(&self.tables.records, &row)?;
        Ok(true)
    }

    /// Runs `work` in one write transaction holding both tables, moving the revision when it
    /// changed anything.
    fn write<R>(
        &self,
        mut work: impl FnMut(&mut RecordTx<'_>) -> Result<(R, bool), Stop>,
    ) -> Result<R, SourceError> {
        let tables = &self.tables;
        tables
            .store
            .write(|tx| {
                tx.hold(&[&tables.records, &tables.revisions])?;
                let (answer, changed) = work(tx)?;
                if changed {
                    tables.bump(tx, self.kind)?;
                }
                Ok::<_, Stop>(answer)
            })
            .map_err(SourceError::from)
    }

    fn snapshot_in(&self, tx: &mut RecordTx<'_>) -> Result<Snapshot<T>, Stop> {
        let revision = self.tables.revision_in(tx, self.kind)?;
        let mut snapshot = Snapshot::new(Revision::new(revision), Vec::new());
        for row in self.tables.rows_in(tx, self.kind)? {
            match self.read(&row)? {
                Read::Record(record) => snapshot.records.push(record),
                Read::Unreadable => snapshot.unreadable.push(row.key),
            }
        }
        Ok(snapshot)
    }
}

impl<T: Keyed + ToValue + FromValue + Clone + Send> Table<T> for DbTable<T> {
    fn load(&self) -> Result<Snapshot<T>, SourceError> {
        self.tables
            .store
            .read(|tx| self.snapshot_in(tx))
            .map_err(SourceError::from)
    }

    fn changes_since(&self, since: Revision) -> Result<Option<Snapshot<T>>, SourceError> {
        let now = self
            .tables
            .store
            .read(|tx| self.tables.revision_in(tx, self.kind))
            .map_err(|error| unavailable(&error))?;
        if now == since.get() {
            return Ok(None);
        }
        self.load().map(Some)
    }

    fn put(&self, record: T) -> Result<(), SourceError> {
        self.write(|tx| Ok(((), self.write_in(tx, &record, false)?)))
    }

    fn put_new(&self, record: T) -> Result<(), SourceError>
    where
        T: Keyed,
    {
        self.write(|tx| Ok(((), self.write_in(tx, &record, true)?)))
    }

    fn replace(&self, record: T) -> Result<(), SourceError>
    where
        T: Keyed,
    {
        let row = self.row(&record)?;
        self.write(|tx| {
            tx.put(&self.tables.records, &row)?;
            Ok(((), true))
        })
    }

    fn remove(&self, key: &str) -> Result<bool, SourceError> {
        if !storable(key) {
            return Ok(false);
        }
        self.write(|tx| {
            let removed = self.remove_in(tx, key)?;
            Ok((removed, removed))
        })
    }

    fn update(&self, make: &mut Update<'_, T>) -> Result<(), SourceError> {
        self.write(|tx| {
            let snapshot = self.snapshot_in(tx)?;
            match make(&snapshot.records)? {
                Some(record) => Ok(((), self.write_in(tx, &record, false)?)),
                None => Ok(((), false)),
            }
        })
    }

    fn mutate(&self, make: &mut Mutate<'_, T>) -> Result<(), SourceError> {
        self.write(|tx| {
            let snapshot = self.snapshot_in(tx)?;
            let change = make(&snapshot.records)?;
            if change.is_empty() {
                return Ok(((), false));
            }
            let mut changed = false;
            for key in &change.remove {
                if !change.put.iter().any(|record| record.key().as_ref() == key)
                    && storable(key)
                    && tx.delete(
                        &self.tables.records,
                        &[DbValue::from(self.kind), DbValue::from(key.as_str())],
                    )?
                {
                    changed = true;
                }
            }
            for record in &change.put {
                if self.write_in(tx, record, false)? {
                    changed = true;
                }
            }
            Ok(((), changed))
        })
    }

    fn get(&self, key: &str) -> Result<Option<T>, SourceError>
    where
        T: Keyed,
    {
        let row = self
            .tables
            .store
            .read(|tx| self.tables.row_in(tx, self.kind, key))
            .map_err(|error| unavailable(&error))?;
        match row {
            None => Ok(None),
            Some(row) => match self.read(&row)? {
                Read::Record(record) => Ok(Some(record)),
                Read::Unreadable => Err(SourceError::Unreadable),
            },
        }
    }

    fn update_one(&self, key: &str, make: &mut UpdateOne<'_, T>) -> Result<(), SourceError>
    where
        T: Keyed,
    {
        self.write(|tx| {
            let current = match self.tables.row_in(tx, self.kind, key)? {
                None => None,
                Some(row) => match self.read(&row)? {
                    Read::Record(record) => Some(record),
                    Read::Unreadable => {
                        return Err(Stop::Refused(SourceError::Unreadable));
                    }
                },
            };
            match make(current.as_ref())? {
                Some(record) if record.key() != key => Err(Stop::Refused(SourceError::invalid(
                    "the record is not the one asked for",
                ))),
                Some(record) => Ok(((), self.write_in(tx, &record, false)?)),
                None => Ok(((), false)),
            }
        })
    }

    fn remove_where(&self, condition: &mut dyn FnMut(&T) -> bool) -> Result<usize, SourceError>
    where
        T: Keyed,
    {
        self.write(|tx| {
            let snapshot = self.snapshot_in(tx)?;
            let mut removed = 0;
            for record in snapshot.records.iter().filter(|record| condition(record)) {
                let key = record.key();
                if tx.delete(
                    &self.tables.records,
                    &[DbValue::from(self.kind), DbValue::from(key.as_ref())],
                )? {
                    removed += 1;
                }
            }
            Ok((removed, removed > 0))
        })
    }

    fn of_account(&self, account: &str) -> Result<Vec<T>, SourceError>
    where
        T: Keyed,
    {
        if !storable(account) {
            return Ok(Vec::new());
        }
        let rows = self
            .tables
            .store
            .read(|tx| {
                tx.find(
                    &self.tables.records,
                    &Filter::eq("kind", self.kind).and(Filter::eq("account", account)),
                    &Order::by_key(),
                    usize::MAX,
                )
            })
            .map_err(|error| unavailable(&error))?;
        let mut records = Vec::with_capacity(rows.len());
        for stored in rows {
            if let Read::Record(record) = self.read(&stored.row)? {
                records.push(record);
            }
        }
        Ok(records)
    }

    fn remove_account(&self, account: &str) -> Result<usize, SourceError>
    where
        T: Keyed,
    {
        if !storable(account) {
            return Ok(0);
        }
        let whose = Filter::eq("kind", self.kind).and(
            Filter::eq("account", account)
                .or(Filter::is_null("account").and(Filter::eq("key", account))),
        );
        self.write(|tx| {
            let removed = tx.delete_where(&self.tables.records, &whose)?;
            Ok((usize::try_from(removed).unwrap_or(usize::MAX), removed > 0))
        })
    }
}
