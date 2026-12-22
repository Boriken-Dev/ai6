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
//! The store modules above speak `io::Result`; [`Tx`] and [`Row`] answer in it, and an error
//! of the layer becomes the `io::ErrorKind` those modules already match on.

use std::collections::BTreeSet;
use std::io;
use std::time::Duration;

pub(crate) use coqui_db::Value;

use super::SqlOptions;
use crate::directorates::registry::ready::{NotReady, NotReadyKind, SchemaMove};

/// The schema version this build writes; a newer database is refused. Version 2 moved the
/// Headquarters lease into the shared lease table.
const SCHEMA_VERSION: i64 = 2;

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
    #[cfg_attr(
        not(any(feature = "sqlite", feature = "postgres")),
        allow(
            dead_code,
            reason = "only a database that can be opened advances a clock"
        )
    )]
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
    #[cfg_attr(
        not(any(feature = "sqlite", feature = "postgres")),
        allow(dead_code, reason = "no database can be opened")
    )]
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
    #[cfg_attr(
        not(feature = "sqlite"),
        allow(
            dead_code,
            reason = "PostgreSQL reads the version in the clock's statement"
        )
    )]
    fn stored_version(&mut self, schema: &coqui_db::Schema) -> coqui_db::Result<i64>;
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
#[cfg(any(feature = "sqlite", feature = "postgres"))]
fn leases() -> coqui_db::Leases {
    coqui_db::Leases::new(LEASES).expect("the lease table's name is an identifier")
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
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

    fn stored_version(&mut self, schema: &coqui_db::Schema) -> coqui_db::Result<i64> {
        schema.stored_version(self)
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
    inner: &'a mut dyn Ops,
}

impl Tx<'_> {
    /// The database's clock, in Unix seconds: one clock for every Station's leases, whatever
    /// their own clocks say.
    pub(crate) fn now(&mut self) -> io::Result<f64> {
        Ok(self.inner.now()?)
    }

    /// Runs one statement and returns how many rows it changed.
    pub(crate) fn execute(&mut self, sql: &str, params: &[Value]) -> io::Result<u64> {
        Ok(self.inner.execute(sql, params)?)
    }

    /// Runs one query and returns every row.
    pub(crate) fn query(&mut self, sql: &str, params: &[Value]) -> io::Result<Vec<Row>> {
        Ok(self
            .inner
            .query(sql, params)?
            .into_iter()
            .map(Row)
            .collect())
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
        Ok(self.inner.acquire_lease(name, holder, ttl)?)
    }

    /// The lease on `name` if it is held and has not lapsed.
    pub(crate) fn current_lease(&mut self, name: &str) -> io::Result<Option<Lease>> {
        Ok(self.inner.current_lease(name)?)
    }

    /// Gives up `holder`'s lease on `name`; `true` when `holder` held it.
    pub(crate) fn release_lease(&mut self, name: &str, holder: &str) -> io::Result<bool> {
        Ok(self.inner.release_lease(name, holder)?)
    }

    /// Runs one query and returns its first row.
    pub(crate) fn query_opt(&mut self, sql: &str, params: &[Value]) -> io::Result<Option<Row>> {
        Ok(self.query(sql, params)?.into_iter().next())
    }
}

/// How the work of a transaction ends: the database refused, or the caller's own work did.
/// `coqui-db` runs the work with an error of one type; the caller's is another.
#[cfg_attr(
    not(any(feature = "sqlite", feature = "postgres")),
    allow(dead_code, reason = "no database can be opened")
)]
enum Stop<E> {
    Sql(coqui_db::Error),
    Work(E),
}

impl<E> From<coqui_db::Error> for Stop<E> {
    fn from(error: coqui_db::Error) -> Self {
        Self::Sql(error)
    }
}

#[cfg_attr(
    not(any(feature = "sqlite", feature = "postgres")),
    allow(dead_code, reason = "no database can be opened")
)]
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
#[cfg(all(test, any(feature = "sqlite", feature = "postgres")))]
pub(crate) type Tally = coqui_db::Stats;

/// The schema: the files, the clock's seed, version 1. `dialect` names the file a refusal sends
/// the reader to.
#[cfg_attr(
    not(any(test, feature = "sqlite", feature = "postgres")),
    allow(
        dead_code,
        reason = "only a database that can be opened reads its schema"
    )
)]
pub(crate) fn schema_of(dialect: coqui_db::Dialect) -> io::Result<coqui_db::Schema> {
    let file = match dialect {
        coqui_db::Dialect::Postgres => "postgres.sql",
        _ => "sqlite.sql",
    };
    Ok(coqui_db::Schema::builder("ai6_schema", SCHEMA_VERSION)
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

/// The statement that makes the lease table: coqui-db's own, joined to the schema's.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
fn lease_table() -> coqui_db::Text {
    leases().schema()
}

/// Without a database driver there is no lease table to make.
#[cfg(not(any(feature = "sqlite", feature = "postgres")))]
fn lease_table() -> coqui_db::Text {
    coqui_db::Text::new().shared("")
}

/// A database a SQL Registry or roster is kept in, with its schema in place.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) struct Database {
    inner: coqui_db::Database,
    schema: coqui_db::Schema,
    /// Opened to read: the schema was not handed to coqui-db, so nothing was made or moved, and
    /// the handle takes no write.
    reading: bool,
    /// The schema version the database held when this handle opened it; a reading handle's note
    /// of what a migrating open would move.
    stored: i64,
    /// The last answer of [`ready`](Self::ready) and when it was given.
    answered: std::sync::Mutex<Option<(std::time::Instant, Result<(), NotReady>)>>,
}

/// Without a database driver nothing can be opened.
#[cfg(not(any(feature = "sqlite", feature = "postgres")))]
pub(crate) struct Database {
    never: std::convert::Infallible,
}

impl std::fmt::Debug for Database {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Database")
            .field("dialect", &self.dialect())
            .finish_non_exhaustive()
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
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
                        "the database file is not there yet; a Station's start makes it",
                    ));
                }
            } else if let Some(parent) = std::path::Path::new(path)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                std::fs::create_dir_all(parent)?;
            }
        }
        let schema = schema_of(location.dialect())?;
        let mut builder = coqui_db::Database::builder(location).settings(options.settings());
        if !reading {
            builder = builder.schema(schema.clone());
        }
        if let Some(password) = options.password() {
            builder = builder.password(password);
        }
        let inner = builder.open()?;
        let mut database = Self {
            inner,
            schema,
            reading,
            stored: SCHEMA_VERSION,
            answered: std::sync::Mutex::new(None),
        };
        if reading {
            database.stored = database.stored_version()?;
        }
        Ok(database)
    }

    /// The version the database stores, 0 when it holds none; a newer one than this build writes
    /// is refused. Reads the catalog and the version table and writes nothing.
    fn stored_version(&self) -> io::Result<i64> {
        let schema = &self.schema;
        let stored = self.inner.read(|tx| -> coqui_db::Result<i64> {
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
        Dialect::of(self.inner.dialect())
    }

    /// Runs `work` in a transaction that writes nothing.
    pub(crate) fn read<T, E: From<io::Error>>(
        &self,
        work: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.inner
            .read(|raw| work(&mut Tx { inner: raw }).map_err(Stop::Work))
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
        self.inner
            .read_lone(|raw| work(&mut Tx { inner: raw }).map_err(Stop::Work))
            .map_err(Stop::into_work)
    }

    /// Runs one query that writes nothing, with no transaction around it (see
    /// [`read_lone`](Self::read_lone)).
    pub(crate) fn read_one(&self, sql: &str, params: &[Value]) -> io::Result<Vec<Row>> {
        Ok(self
            .inner
            .read_one(sql, params)?
            .into_iter()
            .map(Row)
            .collect())
    }

    /// What this handle has asked of the database so far.
    #[cfg(test)]
    pub(crate) fn tally(&self) -> Tally {
        self.inner.stats()
    }

    /// Runs `work` in a write transaction holding `clock`, passing the revision to stamp on
    /// written rows. An error from `work` rolls everything back.
    pub(crate) fn write<T, E: From<io::Error>>(
        &self,
        clock: Clock,
        work: impl FnOnce(&mut Tx<'_>, i64) -> Result<T, E>,
    ) -> Result<T, E> {
        if self.reading {
            return Err(E::from(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "this handle was opened to read and writes nothing",
            )));
        }
        self.inner
            .write(|raw| {
                let mut tx = Tx { inner: raw };
                let revision = bump_clock(&mut tx, clock, &self.schema)
                    .map_err(|error| Stop::Work(E::from(error)))?;
                work(&mut tx, revision).map_err(Stop::Work)
            })
            .map_err(Stop::into_work)
    }

    /// The tables and indexes of the schema's statements in the database, as `CREATE ... IF NOT
    /// EXISTS` looks for them; reading them needs no right beyond connecting.
    pub(crate) fn objects(&self, tx: &mut Tx<'_>) -> io::Result<BTreeSet<String>> {
        Ok(tx.inner.objects(&self.schema)?)
    }
}

#[cfg(not(any(feature = "sqlite", feature = "postgres")))]
impl Database {
    pub(crate) fn open(_location: &str, _refused: &str, _options: &SqlOptions) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this build of ai6 has no SQL support (cargo features `sqlite` and `postgres`)",
        ))
    }

    pub(crate) fn dialect(&self) -> Dialect {
        match self.never {}
    }

    pub(crate) fn read<T, E: From<io::Error>>(
        &self,
        _work: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        match self.never {}
    }

    pub(crate) fn read_lone<T, E: From<io::Error>>(
        &self,
        _work: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        match self.never {}
    }

    pub(crate) fn read_one(&self, _sql: &str, _params: &[Value]) -> io::Result<Vec<Row>> {
        match self.never {}
    }

    pub(crate) fn write<T, E: From<io::Error>>(
        &self,
        _clock: Clock,
        _work: impl FnOnce(&mut Tx<'_>, i64) -> Result<T, E>,
    ) -> Result<T, E> {
        match self.never {}
    }

    pub(crate) fn schema_move(&self) -> Option<SchemaMove> {
        match self.never {}
    }

    pub(crate) fn ready(&self, _within: Duration) -> Result<(), NotReady> {
        match self.never {}
    }

    pub(crate) fn objects(&self, _tx: &mut Tx<'_>) -> io::Result<BTreeSet<String>> {
        match self.never {}
    }
}

/// Moves `clock` on and returns its revision, which the write stamps on its rows. Taking the
/// row holds every other writer off until this transaction ends, so what else the transaction
/// must know of the database comes in the same statement on PostgreSQL: each statement is a
/// round trip held under that lock.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
fn bump_clock(tx: &mut Tx<'_>, clock: Clock, schema: &coqui_db::Schema) -> io::Result<i64> {
    let missing = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the {} clock row is missing", clock.name()),
        )
    };
    let (revision, version) = match Dialect::of(tx.inner.dialect()) {
        #[cfg(feature = "postgres")]
        Dialect::Postgres => {
            let row = tx
                .query_opt(
                    "UPDATE ai6_clock SET revision = revision + 1 WHERE name = $1 \
                     RETURNING revision, (SELECT max(version) FROM ai6_schema)",
                    &[clock.name().into()],
                )?
                .ok_or_else(missing)?;
            (row.int(0)?, row.opt_int(1)?.unwrap_or(0))
        }
        #[cfg(feature = "sqlite")]
        Dialect::Sqlite => {
            let revision = tx
                .query_opt(
                    "UPDATE ai6_clock SET revision = revision + 1 WHERE name = $1 RETURNING revision",
                    &[clock.name().into()],
                )?
                .ok_or_else(missing)?
                .int(0)?;
            (revision, tx.inner.stored_version(schema)?)
        }
    };
    // A newer ai6 may have migrated the database since this handle opened it; this build
    // must not write records in a shape it no longer knows.
    schema.check_version(version)?;
    Ok(revision)
}
