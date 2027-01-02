//! AI6's layer over [`coqui_db`]: one database behind one transaction API.
//!
//! Statements are written once, with PostgreSQL's `$1` parameters; `coqui-db` reads them on
//! SQLite and owns the connections, the isolation of each kind of transaction, the reconnects
//! and the schema's migration. What stays here is the Registry's clock: every write
//! transaction starts by advancing its clock row in `ai6_clock`. That row lock serializes
//! writers across processes, as the file Registry's directory lock does, and the new number is
//! the revision the transaction stamps on each row it writes. On PostgreSQL, writes run `READ
//! COMMITTED` whatever the server's default, so each statement after the lock sees what the
//! previous holder committed, and reads run `REPEATABLE READ READ ONLY`, so a read of several
//! tables sees one commit.
//!
//! A family with tables of records ([`super::records_1`], [`super::records_2`]) is read and written through
//! [`Tx::records`], in the same transaction as the SQL of the families that are still text. A
//! write of such families alone takes no clock ([`Database::write_records`]): it holds its
//! tables' counters, which serialize their writers in the same way.
//!
//! The store modules above speak `io::Result`; [`Tx`] and [`Row`] answer in it, and an error
//! of the layer becomes the `io::ErrorKind` those modules already match on.

use std::collections::BTreeSet;
use std::io;
use std::time::Duration;

pub(crate) use coqui_db::Value;
use coqui_db::records::{RecordTx, Store};

use super::{SqlOptions, moves};
use crate::directorates::registry::ready::{NotReady, NotReadyKind, SchemaMove};

/// The schema version this build writes; a newer database is refused. Version 2 moved the
/// Headquarters lease into the shared lease table; version 3 moved the audit log, the Station
/// logbooks and the Runs into tables of records, version 4 green ink, the final reports and the
/// charges, and version 5 the usage ledgers, the timeline, Moneypenny's log, the Runs' contexts,
/// the Run ledgers, the access tokens, the Cables, the Reports, the quarantines, the clearance
/// grants, the holds, the API keys and the Sleeper authorizations, and version 6 the briefs with
/// their leases, the Mission ids, the Mission proposals and the Source cursors, and version 7 the pool
/// accounts, whose claims became seats ([`moves`]).
pub(super) const SCHEMA_VERSION: i64 = 7;

/// The statements of version 2: what the old Headquarters lease table held moves into
/// [`LEASES`], the term with it, and the table goes.
const LEASE_STEP: &str = include_str!("schema/step_2_leases.sql");

/// Where leases are kept: Headquarters and the gateway's write leases, one row for each name.
pub(crate) const LEASES: &str = "ai6_leases";

/// The name of the Headquarters lease in [`LEASES`].
pub(crate) const HEADQUARTERS_LEASE: &str = "headquarters";

pub(crate) use coqui_db::Lease;

const SQLITE_SCHEMA: &str = include_str!("schema/sqlite.sql");
const POSTGRES_SCHEMA: &str = include_str!("schema/postgres.sql");

/// The clock rows, one per [`Clock`]; the seed of the schema, run until both are there.
const CLOCK_SEED: &str = "INSERT INTO ai6_clock (name, revision) VALUES ('registry', 0), ('config', 0) \
                          ON CONFLICT (name) DO NOTHING";

/// How many clock rows the seed makes.
const CLOCK_ROWS: i64 = 2;

/// With the schema's name, serializes concurrent migrations of one PostgreSQL schema.
const MIGRATION_LOCK: i64 = 0x0a16_5c4e;

/// Which clock row a write transaction advances.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Clock {
    /// The Registry's records.
    Registry,
    /// The roster's records.
    Config,
}

impl Clock {
    fn name(self) -> &'static str {
        match self {
            Self::Registry => "registry",
            Self::Config => "config",
        }
    }
}

/// The SQL dialect of a [`Database`]: a variant for each database this build has a driver for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    #[cfg(feature = "sqlite")]
    Sqlite,
    #[cfg(feature = "postgres")]
    Postgres,
}

impl Dialect {
    /// The expression for the database's clock, in Unix seconds, as `Tx::now` reads it.
    pub(crate) fn now_expr(self) -> &'static str {
        match self {
            #[cfg(feature = "sqlite")]
            Self::Sqlite => coqui_db::Dialect::Sqlite.now_expr(),
            #[cfg(feature = "postgres")]
            Self::Postgres => coqui_db::Dialect::Postgres.now_expr(),
        }
    }

    /// The dialect of a database this build opened.
    fn of(dialect: coqui_db::Dialect) -> Self {
        match dialect {
            #[cfg(feature = "sqlite")]
            coqui_db::Dialect::Sqlite => Self::Sqlite,
            #[cfg(feature = "postgres")]
            coqui_db::Dialect::Postgres => Self::Postgres,
            // The layer refuses to open a database whose driver is off.
            _ => unreachable!("a database of a dialect this build lacks was opened"),
        }
    }
}

/// One result row.
#[derive(Debug, Clone)]
pub(crate) struct Row(coqui_db::Row);

impl Row {
    /// The value of a column as the database gave it.
    pub(crate) fn value(&self, index: usize) -> io::Result<Value> {
        self.0
            .get(index)
            .cloned()
            .ok_or_else(|| io::Error::other("a row has fewer columns than were asked for"))
    }

    pub(crate) fn text(&self, index: usize) -> io::Result<String> {
        Ok(self.0.text(index)?)
    }

    pub(crate) fn opt_text(&self, index: usize) -> io::Result<Option<String>> {
        Ok(self.0.opt_text(index)?)
    }

    pub(crate) fn int(&self, index: usize) -> io::Result<i64> {
        Ok(self.0.int(index)?)
    }

    pub(crate) fn opt_int(&self, index: usize) -> io::Result<Option<i64>> {
        Ok(self.0.opt_int(index)?)
    }

    pub(crate) fn bytes(&self, index: usize) -> io::Result<Vec<u8>> {
        Ok(self.0.bytes(index)?)
    }

    pub(crate) fn real(&self, index: usize) -> io::Result<f64> {
        Ok(self.0.real(index)?)
    }
}

/// What a transaction of the layer does, as one object whatever its lifetime, so that [`Tx`]
/// has the one lifetime the store modules name.
trait Ops {
    fn dialect(&self) -> coqui_db::Dialect;
    fn now(&mut self) -> coqui_db::Result<f64>;
    fn execute(&mut self, sql: &str, params: &[Value]) -> coqui_db::Result<u64>;
    fn query(&mut self, sql: &str, params: &[Value]) -> coqui_db::Result<Vec<coqui_db::Row>>;
    fn objects(&mut self, schema: &coqui_db::Schema) -> coqui_db::Result<BTreeSet<String>>;
    fn acquire_lease(
        &mut self,
        name: &str,
        holder: &str,
        ttl: Duration,
    ) -> coqui_db::Result<Option<Lease>>;
    fn release_lease(&mut self, name: &str, holder: &str) -> coqui_db::Result<bool>;
    fn current_lease(&mut self, name: &str) -> coqui_db::Result<Option<Lease>>;
}

/// The lease table's handle.
fn leases() -> coqui_db::Leases {
    coqui_db::Leases::new(LEASES).expect("the lease table's name is an identifier")
}

impl Ops for coqui_db::Transaction<'_> {
    fn dialect(&self) -> coqui_db::Dialect {
        coqui_db::Transaction::dialect(self)
    }

    fn now(&mut self) -> coqui_db::Result<f64> {
        coqui_db::Transaction::now(self)
    }

    fn execute(&mut self, sql: &str, params: &[Value]) -> coqui_db::Result<u64> {
        coqui_db::Transaction::execute(self, sql, params)
    }

    fn query(&mut self, sql: &str, params: &[Value]) -> coqui_db::Result<Vec<coqui_db::Row>> {
        coqui_db::Transaction::query(self, sql, params)
    }

    fn objects(&mut self, schema: &coqui_db::Schema) -> coqui_db::Result<BTreeSet<String>> {
        schema.objects_present(self)
    }

    fn acquire_lease(
        &mut self,
        name: &str,
        holder: &str,
        ttl: Duration,
    ) -> coqui_db::Result<Option<Lease>> {
        leases().acquire(self, name, holder, ttl)
    }

    fn release_lease(&mut self, name: &str, holder: &str) -> coqui_db::Result<bool> {
        leases().release(self, name, holder)
    }

    fn current_lease(&mut self, name: &str) -> coqui_db::Result<Option<Lease>> {
        leases().current(self, name)
    }
}

/// An open transaction.
pub(crate) struct Tx<'a> {
    inner: Inner<'a>,
    /// What a move carries from one row to the next: a key and a sum.
    pub(super) carried: Option<(String, i64)>,
}

/// What a transaction stands on.
enum Inner<'a> {
    /// The record tables of this build, with the SQL beside them in the same transaction, and the
    /// store they are of.
    Records(RecordTx<'a>, &'a Store),
    /// SQL alone: a reading handle on a database whose rows have not moved to records yet, and the
    /// schema version it holds.
    Plain(&'a mut dyn Ops, i64),
}

/// What a reading handle says of a statement a database of schema `stored` cannot answer.
fn behind(stored: i64) -> String {
    format!(
        "the database is at schema {stored} and this build reads this from schema \
         {SCHEMA_VERSION}: `ai6 registry move` moves it, as the start of a Station or of the \
         gateway does, and the build that runs on schema {stored} cannot open it afterwards; \
         nothing was changed"
    )
}

/// The failure of a reading handle's statement on a database of schema `stored`: a table or column
/// a later schema brought is not there, which the database says in words that name no way out.
fn unread(stored: i64, error: coqui_db::Error) -> io::Error {
    let error = io::Error::from(error);
    if stored < SCHEMA_VERSION && error.kind() == io::ErrorKind::Other {
        return io::Error::other(format!("{error}; {}", behind(stored)));
    }
    error
}

impl<'a> Tx<'a> {
    /// The record operations of this transaction. [`RecordTx::hold`] comes before the reads a
    /// write decides on, once for a transaction, naming every table of records it writes.
    pub(crate) fn records(&mut self) -> io::Result<&mut RecordTx<'a>> {
        match &mut self.inner {
            Inner::Records(records, _) => Ok(records),
            Inner::Plain(_, stored) => {
                Err(io::Error::new(io::ErrorKind::Unsupported, behind(*stored)))
            }
        }
    }

    fn sql<T>(&mut self, work: impl FnOnce(&mut dyn Ops) -> coqui_db::Result<T>) -> io::Result<T> {
        Ok(match &mut self.inner {
            Inner::Records(records, _) => records.sql(|tx| work(tx))?,
            Inner::Plain(tx, stored) => work(*tx).map_err(|error| unread(*stored, error))?,
        })
    }

    /// Runs `work` on record operations with a hold of their own, in this same transaction. For a
    /// move alone: its one hold names every table, and a crate that writes its own tables takes
    /// them itself. What `work` holds must be held already, so that it waits for nobody.
    pub(super) fn held_again<T>(
        &mut self,
        work: impl FnOnce(&mut RecordTx<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        let Inner::Records(records, store) = &mut self.inner else {
            return Err(io::Error::from(io::ErrorKind::Unsupported));
        };
        let store: &Store = store;
        records.sql(|raw| Ok(work(&mut RecordTx::within(raw, store)?)))?
    }

    /// The database's clock, in Unix seconds: one clock for every Station's leases, whatever
    /// their own clocks say.
    pub(crate) fn now(&mut self) -> io::Result<f64> {
        self.sql(|tx| tx.now())
    }

    /// Whether the database is PostgreSQL.
    pub(super) fn is_postgres(&mut self) -> io::Result<bool> {
        self.sql(|tx| Ok(tx.dialect() == coqui_db::Dialect::Postgres))
    }

    /// Runs one statement and returns how many rows it changed.
    pub(crate) fn execute(&mut self, sql: &str, params: &[Value]) -> io::Result<u64> {
        self.sql(|tx| tx.execute(sql, params))
    }

    /// Runs one query and returns every row.
    pub(crate) fn query(&mut self, sql: &str, params: &[Value]) -> io::Result<Vec<Row>> {
        let rows = self.sql(|tx| tx.query(sql, params))?;
        Ok(rows.into_iter().map(Row).collect())
    }

    /// Asks for the lease `name` for `holder` for `ttl` from this transaction's instant on the
    /// database's clock: the lease when `holder` now holds it (taken, or renewed with the same
    /// term), `None` while another holder's is live. Needs the transaction of a write.
    pub(crate) fn acquire_lease(
        &mut self,
        name: &str,
        holder: &str,
        ttl: Duration,
    ) -> io::Result<Option<Lease>> {
        self.sql(|tx| tx.acquire_lease(name, holder, ttl))
    }

    /// The lease on `name` if it is held and has not lapsed.
    pub(crate) fn current_lease(&mut self, name: &str) -> io::Result<Option<Lease>> {
        self.sql(|tx| tx.current_lease(name))
    }

    /// Gives up `holder`'s lease on `name`; `true` when `holder` held it.
    pub(crate) fn release_lease(&mut self, name: &str, holder: &str) -> io::Result<bool> {
        self.sql(|tx| tx.release_lease(name, holder))
    }

    /// Runs one query and returns its first row.
    pub(crate) fn query_opt(&mut self, sql: &str, params: &[Value]) -> io::Result<Option<Row>> {
        Ok(self.query(sql, params)?.into_iter().next())
    }
}

/// How the work of a transaction ends: the database refused, or the caller's own work did.
/// `coqui-db` runs the work with an error of one type; the caller's is another.
enum Stop<E> {
    Sql(coqui_db::Error),
    Work(E),
}

impl<E> From<coqui_db::Error> for Stop<E> {
    fn from(error: coqui_db::Error) -> Self {
        Self::Sql(error)
    }
}

impl<E: From<io::Error>> Stop<E> {
    fn into_work(self) -> E {
        match self {
            Self::Sql(error) => E::from(io::Error::from(error)),
            Self::Work(error) => error,
        }
    }
}

/// How much a handle asked of its database: transactions and the statements run in them or
/// alone.
pub(crate) type Tally = coqui_db::Stats;

/// The schema this build writes, for `dialect`.
#[cfg(test)]
pub(crate) fn schema_of(dialect: coqui_db::Dialect) -> io::Result<coqui_db::Schema> {
    schema_at(dialect, SCHEMA_VERSION)
}

/// The schema of the SQL families at `version`: the files, the clock's seed and the steps in SQL.
/// The versions after 2 have no step here: each is written with the rows it moves ([`moves`]).
/// `dialect` names the file a refusal sends the reader to.
pub(super) fn schema_at(dialect: coqui_db::Dialect, version: i64) -> io::Result<coqui_db::Schema> {
    let file = match dialect {
        coqui_db::Dialect::Postgres => "postgres.sql",
        _ => "sqlite.sql",
    };
    Ok(coqui_db::Schema::builder("ai6_schema", version)
        .lock_key(MIGRATION_LOCK)
        .label(&format!(
            "crates/ai6/src/directorates/registry/sql/schema/{file}"
        ))
        .objects(
            coqui_db::Text::new()
                .sqlite(SQLITE_SCHEMA)
                .postgres(POSTGRES_SCHEMA)
                .and(lease_table()),
        )
        .step(2, coqui_db::Text::new().shared(LEASE_STEP))
        .seed(
            coqui_db::Text::new().shared(CLOCK_SEED),
            "SELECT count(*) FROM ai6_clock",
            CLOCK_ROWS,
        )
        .build()?)
}

/// How often [`Database::open`] ran for each location text, for the tests that hold a Station to
/// one open of its location.
#[cfg(test)]
pub(crate) mod opens {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};

    static OPENED: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

    pub(super) fn count(location: &str) {
        *OPENED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .entry(location.to_owned())
            .or_default() += 1;
    }

    /// The opens of `location` so far.
    pub(crate) fn of(location: &str) -> usize {
        OPENED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|opened| opened.get(location).copied())
            .unwrap_or(0)
    }
}

/// The databases a program has opened, one for each location and password: the Registry and the
/// roster of a Station that name the same database share one handle, one pool of connections and
/// one check of the schema. Clones share what was opened.
///
/// A [`SqlOptions`] made with [`SqlOptionsBuilder::databases`](super::SqlOptionsBuilder::databases)
/// opens through it; without one, each open is its own. The first open of a location decides its
/// pool and timeouts.
#[derive(Clone, Default)]
pub struct SqlDatabases {
    opened: std::sync::Arc<std::sync::Mutex<Vec<Shared>>>,
}

struct Shared {
    location: String,
    password: Option<zeroize::Zeroizing<String>>,
    /// Whether the handle was opened to migrate: a reading handle is never handed to a writer.
    migrates: bool,
    database: std::sync::Arc<Database>,
}

impl std::fmt::Debug for SqlDatabases {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqlDatabases")
            .field("opened", &self.opened())
            .finish()
    }
}

impl SqlDatabases {
    /// Nothing opened yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The statements every database opened through this has run so far. On a database far away
    /// each one is a round trip, so a program (and a test) that must not ask more than it needs
    /// counts them.
    pub fn statements(&self) -> u64 {
        self.asked().1
    }

    /// [`statements`](Self::statements) of the databases opened at `location` alone, for a process
    /// that opens several.
    pub fn statements_at(&self, location: &str) -> u64 {
        self.opened
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|shared| shared.location == location)
            .map(|shared| shared.database.tally().statements)
            .sum()
    }

    /// The transactions every database opened through this has made so far; each costs a round
    /// trip to begin and one to end besides its statements.
    pub fn transactions(&self) -> u64 {
        self.asked().0
    }

    /// The transactions and statements, in one look at the databases.
    fn asked(&self) -> (u64, u64) {
        self.opened
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|shared| shared.database.tally())
            .fold((0, 0), |(transactions, statements), stats| {
                (
                    transactions + stats.transactions,
                    statements + stats.statements,
                )
            })
    }

    /// How many databases have been opened through this.
    pub fn opened(&self) -> usize {
        self.opened
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// The database at `location` for these options: the one already open, else a new one.
    pub(crate) fn open(
        &self,
        location: &str,
        options: &SqlOptions,
    ) -> io::Result<std::sync::Arc<Database>> {
        let mut opened = self
            .opened
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let password = options.password();
        if let Some(found) = opened.iter().find(|shared| {
            shared.location == location
                && shared.migrates == options.migrates()
                && shared.password.as_ref().map(|text| text.as_str()) == password
        }) {
            return Ok(found.database.clone());
        }
        let database = std::sync::Arc::new(Database::open(location, options)?);
        opened.push(Shared {
            location: location.to_owned(),
            migrates: options.migrates(),
            password: password.map(|text| zeroize::Zeroizing::new(text.to_owned())),
            database: database.clone(),
        });
        Ok(database)
    }
}

/// Builds a handle on `location` with the settings it is given and the password of `options`.
fn builder_of<'a>(
    location: &'a coqui_db::Location,
    options: &'a SqlOptions,
) -> impl Fn(coqui_db::Settings) -> coqui_db::DatabaseBuilder + 'a {
    move |settings| {
        let builder = coqui_db::Database::builder(location.clone()).settings(settings);
        match options.password() {
            Some(password) => builder.password(password),
            None => builder,
        }
    }
}

/// The statement that makes the lease table: coqui-db's own, joined to the schema's.
fn lease_table() -> coqui_db::Text {
    leases().schema()
}

/// A database a SQL Registry or roster is kept in, with its schema in place.
pub(crate) struct Database {
    kept: Kept,
    schema: coqui_db::Schema,
    /// Opened to read: the schema was not handed to coqui-db, so nothing was made or moved, and
    /// the handle takes no write.
    reading: bool,
    /// The schema version the database held when this handle opened it; a reading handle's note
    /// of what a migrating open would move.
    stored: i64,
    /// The tables the move to this build's kept, of those it can keep: what is removed for good
    /// goes from them too. Read once: only a move, before any handle, makes or renames one.
    keeps: Vec<&'static str>,
    /// The tables that came without a schema version of their own and are not there: only a handle
    /// that reads can find a database of this schema without one.
    lacks: Vec<&'static str>,
    /// When each Station last checked in through this handle, by the database's clock: one that did
    /// lately was not silent, so nothing need be read to know it.
    checked_in: std::sync::Mutex<std::collections::BTreeMap<String, f64>>,
    /// The last answer of [`ready`](Self::ready) and when it was given.
    answered: std::sync::Mutex<Option<(std::time::Instant, Result<(), NotReady>)>>,
}

/// The one database handle, with the record tables over it or without them.
enum Kept {
    Records(Store),
    Plain(coqui_db::Database),
}

impl std::fmt::Debug for Database {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Database")
            .field("dialect", &self.dialect())
            .finish_non_exhaustive()
    }
}

impl Database {
    /// Opens the database at `location_text`. With [`SqlOptions::migrates`] it brings the schema
    /// up to date; without, nothing is made or moved: the handle reads the stored version and
    /// compares it, refuses a newer one, and takes no write. A location that is neither a
    /// SQLite file nor a PostgreSQL URL is refused in coqui-db's words.
    pub(crate) fn open(location_text: &str, options: &SqlOptions) -> io::Result<Self> {
        #[cfg(test)]
        opens::count(location_text);
        let location = coqui_db::Location::parse(location_text)?;
        let reading = !options.migrates();
        // A SQLite file in a directory that is not there yet (a first start in a new account).
        if let Some(path) = location.sqlite_path() {
            if reading {
                // Opening a missing file would make it.
                if !std::path::Path::new(path).exists() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "the database file is not there yet: the start of a Station makes it, \
                         and so does `ai6 registry move`",
                    ));
                }
            } else if let Some(parent) = std::path::Path::new(path)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                std::fs::create_dir_all(parent)?;
            }
        }
        let dialect = location.dialect();
        let builder = builder_of(&location, options);
        let schema = schema_at(dialect, SCHEMA_VERSION)?;
        let mut database = Self {
            kept: if reading {
                // The one connection a reading open makes: it reads the stored version and the
                // marks' table, and then is the store's own, so a check of a database that is far
                // away connects once.
                let mut settings = options.settings();
                settings.read_only = true;
                Kept::Plain(builder(settings).open()?)
            } else {
                moves::run(dialect, options.settings(), &builder, options.anywhere)?;
                let open = || builder(options.settings()).schema(schema.clone()).open();
                Kept::Records(match dialect {
                    coqui_db::Dialect::Postgres => moves::store_after_others(open)?,
                    _ => moves::store_over(open()?)?,
                })
            },
            schema,
            reading,
            stored: SCHEMA_VERSION,
            keeps: Vec::new(),
            lacks: Vec::new(),
            checked_in: std::sync::Mutex::default(),
            answered: std::sync::Mutex::new(None),
        };
        if reading {
            database.stored = database.stored_version()?;
            database.lacks = moves::lacking(&database)?;
        }
        if database.stored == SCHEMA_VERSION {
            if reading {
                // A store over a handle that writes nothing only checks what is there.
                database = database.over_records()?;
            }
            database.keeps = moves::kept(&database)?;
        }
        Ok(database)
    }

    /// This handle with the record tables over its connection, when it has none yet: the
    /// connection that read the stored version is kept, not opened again.
    fn over_records(self) -> io::Result<Self> {
        let Self {
            kept,
            schema,
            reading,
            stored,
            keeps,
            lacks,
            checked_in,
            answered,
        } = self;
        let kept = match kept {
            Kept::Plain(inner) => Kept::Records(moves::store_without(inner, &lacks)?),
            records @ Kept::Records(_) => records,
        };
        Ok(Self {
            kept,
            schema,
            reading,
            stored,
            keeps,
            lacks,
            checked_in,
            answered,
        })
    }

    /// The database at `location_text`, of the schema of this build, for the move back of its
    /// rows; what an earlier build left is not moved forward first.
    pub(super) fn open_moved(location_text: &str, options: &SqlOptions) -> io::Result<Self> {
        let location = coqui_db::Location::parse(location_text)?;
        let builder = builder_of(&location, options);
        let settings = moves::patient(options.settings());
        let reading = Self::open(
            location_text,
            &options.clone().into_builder().migrate(false).build(),
        )?;
        if reading.stored != SCHEMA_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "the database is at schema {}, which the earlier build reads: there is \
                     nothing to move back",
                    reading.stored
                ),
            ));
        }
        let store = moves::store_over(builder(settings).open()?)?;
        Self::moving(store, location.dialect())
    }

    /// A handle over `store` for a move of rows between the schemas.
    pub(super) fn moving(store: Store, dialect: coqui_db::Dialect) -> io::Result<Self> {
        Ok(Self {
            kept: Kept::Records(store),
            schema: schema_at(dialect, SCHEMA_VERSION)?,
            reading: false,
            stored: SCHEMA_VERSION,
            keeps: Vec::new(),
            lacks: Vec::new(),
            checked_in: std::sync::Mutex::default(),
            answered: std::sync::Mutex::new(None),
        })
    }

    /// What the tables of records lack or keep otherwise than declared, each of them looked at.
    pub(super) fn at_fault(&self) -> io::Result<Option<String>> {
        let Kept::Records(store) = &self.kept else {
            return Ok(None);
        };
        match store.check() {
            Ok(()) => Ok(None),
            // `NoStore`: every table is gone.
            Err(error)
                if matches!(
                    error.kind(),
                    coqui_db::ErrorKind::SchemaLacking | coqui_db::ErrorKind::NoStore
                ) =>
            {
                Ok(Some(error.to_string()))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// When `station` last checked in through this handle, on the database's clock.
    pub(super) fn checked_in(&self, station: &str) -> Option<f64> {
        self.checked_in
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(station)
            .copied()
    }

    /// Notes that `station` checked in through this handle at `now`.
    pub(super) fn note_check_in(&self, station: &str, now: f64) {
        self.checked_in
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(station.to_owned(), now);
    }

    /// Whether `table`, one that came without a schema version of its own, is there to be read.
    pub(super) fn has(&self, table: &str) -> bool {
        !self.lacks.contains(&table)
    }

    pub(super) fn inner(&self) -> &coqui_db::Database {
        match &self.kept {
            Kept::Records(store) => store.database().expect("a store opened on a database"),
            Kept::Plain(inner) => inner,
        }
    }

    /// The transaction the store modules take, over one of this handle's.
    fn begin<'t>(&'t self, raw: &'t mut coqui_db::Transaction<'_>) -> coqui_db::Result<Tx<'t>> {
        Ok(Tx {
            inner: match &self.kept {
                Kept::Records(store) => Inner::Records(RecordTx::within(raw, store)?, store),
                Kept::Plain(_) => Inner::Plain(raw, self.stored),
            },
            carried: None,
        })
    }

    /// The version the database stores, 0 when it holds none; a newer one than this build writes
    /// is refused. Reads the catalog and the version table and writes nothing.
    fn stored_version(&self) -> io::Result<i64> {
        let schema = &self.schema;
        let stored = self.inner().read(|tx| -> coqui_db::Result<i64> {
            let present = schema.objects_present(tx)?;
            if present.contains(&schema.version_table().to_ascii_lowercase()) {
                schema.stored_version(tx)
            } else {
                Ok(0)
            }
        })?;
        schema.check_version(stored)?;
        Ok(stored)
    }

    /// What a migrating open of this database would move: `None` when the schema is the one
    /// this build writes. Only a reading handle knows; a migrating one has moved it already.
    pub(crate) fn schema_move(&self) -> Option<SchemaMove> {
        (self.reading && self.stored < SCHEMA_VERSION).then_some(SchemaMove {
            from: self.stored,
            to: SCHEMA_VERSION,
        })
    }

    /// Whether the database takes this build's writes: the stored version is one it writes. The
    /// answer is kept for `within`, so a probe is no load.
    pub(crate) fn ready(&self, within: Duration) -> Result<(), NotReady> {
        let mut answered = self
            .answered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((at, answer)) = answered.as_ref()
            && at.elapsed() < within
        {
            return answer.clone();
        }
        let answer = match self.stored_version() {
            Ok(_) => Ok(()),
            Err(error) => Err(NotReady {
                kind: if error.kind() == io::ErrorKind::Unsupported {
                    NotReadyKind::Newer
                } else {
                    NotReadyKind::Unanswered
                },
                detail: error.to_string(),
            }),
        };
        *answered = Some((std::time::Instant::now(), answer.clone()));
        answer
    }

    pub(crate) fn dialect(&self) -> Dialect {
        Dialect::of(self.inner().dialect())
    }

    /// Whether the move to this build's tables kept the old one under this name.
    pub(super) fn keeps(&self, kept: &str) -> bool {
        self.keeps.contains(&kept)
    }

    /// Whether the database is PostgreSQL, for a catalog read that differs by dialect.
    pub(super) fn is_postgres(&self) -> bool {
        self.inner().dialect() == coqui_db::Dialect::Postgres
    }

    /// Runs `work` in a transaction that writes nothing.
    pub(crate) fn read<T, E: From<io::Error>>(
        &self,
        work: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.inner()
            .read(|raw| work(&mut self.begin(raw)?).map_err(Stop::Work))
            .map_err(Stop::into_work)
    }

    /// Runs `work`, which asks the database one question, with no transaction around it where
    /// the database has none to spare: on PostgreSQL the statement goes out on its own, one
    /// round trip where a transaction around it takes three and holds the connection idle in
    /// a transaction between them. A second statement is refused: a read of several needs one
    /// snapshot, which is [`read`](Self::read).
    pub(crate) fn read_lone<T, E: From<io::Error>>(
        &self,
        work: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.inner()
            .read_lone(|raw| work(&mut self.begin(raw)?).map_err(Stop::Work))
            .map_err(Stop::into_work)
    }

    /// Runs one query that writes nothing, with no transaction around it (see
    /// [`read_lone`](Self::read_lone)).
    pub(crate) fn read_one(&self, sql: &str, params: &[Value]) -> io::Result<Vec<Row>> {
        Ok(self
            .inner()
            .read_one(sql, params)
            .map_err(|error| unread(self.stored, error))?
            .into_iter()
            .map(Row)
            .collect())
    }

    /// What this handle has asked of the database so far.
    pub(crate) fn tally(&self) -> Tally {
        self.inner().stats()
    }

    /// Runs `work` in a write transaction holding `clock`, passing the revision to stamp on
    /// written rows. An error from `work` rolls everything back.
    pub(crate) fn write<T, E: From<io::Error>>(
        &self,
        clock: Clock,
        work: impl FnOnce(&mut Tx<'_>, i64) -> Result<T, E>,
    ) -> Result<T, E> {
        self.writes()?;
        self.inner()
            .write(|raw| {
                let mut tx = self.begin(raw)?;
                let revision = self
                    .bump_clock(&mut tx, clock)
                    .map_err(|error| Stop::Work(E::from(error)))?;
                work(&mut tx, revision).map_err(Stop::Work)
            })
            .map_err(Stop::into_work)
    }

    /// Runs `work`, which writes tables of records alone and decides on nothing else, in a write
    /// transaction that takes no clock: [`RecordTx::hold`] of what it writes, its first step,
    /// waits for the earlier writers of those tables only. An error from `work` rolls everything
    /// back, as does a schema this build does not write: it is read once `work` holds its tables,
    /// which a move holds too.
    /// A Station's check-in is written here as well: one row that no other writer replaces.
    pub(crate) fn write_records<T, E: From<io::Error>>(
        &self,
        work: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.write_any_version(|tx| {
            let answer = work(tx)?;
            self.check_current(version_in(tx)?)?;
            Ok(answer)
        })
    }

    /// As [`write_records`](Self::write_records), whatever the schema: a move changes it.
    pub(super) fn write_any_version<T, E: From<io::Error>>(
        &self,
        work: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.writes()?;
        self.inner()
            .write(|raw| work(&mut self.begin(raw)?).map_err(Stop::Work))
            .map_err(Stop::into_work)
    }

    fn writes(&self) -> io::Result<()> {
        if self.reading {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "this handle was opened to read and writes nothing",
            ));
        }
        Ok(())
    }

    /// The tables and indexes of the schema's statements in the database, as `CREATE ... IF NOT
    /// EXISTS` looks for them; reading them needs no right beyond connecting.
    pub(crate) fn objects(&self, tx: &mut Tx<'_>) -> io::Result<BTreeSet<String>> {
        tx.sql(|tx| tx.objects(&self.schema))
    }
}

impl Database {
    /// Moves `clock` on and returns its revision, which the write stamps on its rows. Taking the
    /// row holds every other writer that takes it off until this transaction ends, so what else
    /// the transaction must know of the database comes in the same statement on PostgreSQL: each
    /// statement is a round trip held under that lock.
    fn bump_clock(&self, tx: &mut Tx<'_>, clock: Clock) -> io::Result<i64> {
        const BUMP: &str = "UPDATE ai6_clock SET revision = revision + 1 WHERE name = $1";
        let missing = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the {} clock row is missing", clock.name()),
            )
        };
        let (revision, version) = match self.dialect() {
            #[cfg(feature = "postgres")]
            Dialect::Postgres => {
                let sql =
                    format!("{BUMP} RETURNING revision, (SELECT max(version) FROM ai6_schema)");
                let row = tx
                    .query_opt(&sql, &[clock.name().into()])?
                    .ok_or_else(missing)?;
                (row.int(0)?, row.opt_int(1)?.unwrap_or(0))
            }
            #[cfg(feature = "sqlite")]
            Dialect::Sqlite => {
                let sql = format!("{BUMP} RETURNING revision");
                let revision = tx
                    .query_opt(&sql, &[clock.name().into()])?
                    .ok_or_else(missing)?
                    .int(0)?;
                (revision, version_in(tx)?)
            }
        };
        self.check_current(version)?;
        Ok(revision)
    }

    /// Refuses a write to a database of schema `version` when this build writes another: a newer
    /// ai6 may have migrated the database since this handle opened it, or a person moved it back.
    fn check_current(&self, version: i64) -> io::Result<()> {
        self.schema.check_version(version)?;
        if version < SCHEMA_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "the database was moved back to schema {version} since this process opened it, \
                     and this build writes schema {SCHEMA_VERSION}: start it again, which moves the \
                     database forward, or run the build it was moved back for"
                ),
            ));
        }
        Ok(())
    }
}

/// The schema version the database holds, 0 when it records none.
pub(super) fn version_in(tx: &mut Tx<'_>) -> io::Result<i64> {
    let row = tx.query_opt("SELECT max(version) FROM ai6_schema", &[])?;
    Ok(row
        .map(|row| row.opt_int(0))
        .transpose()?
        .flatten()
        .unwrap_or(0))
}
