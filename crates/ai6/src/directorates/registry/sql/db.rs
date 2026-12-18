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

pub(crate) use coqui_db::Value;

use super::SqlOptions;

/// The schema version this build writes; a newer database is refused.
const SCHEMA_VERSION: i64 = 1;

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

/// The location `text` names; `refused` is said when it is neither a SQLite file nor a
/// PostgreSQL URL.
#[cfg_attr(
    not(any(feature = "sqlite", feature = "postgres")),
    allow(dead_code, reason = "no database can be opened")
)]
fn location(text: &str, refused: &str) -> io::Result<coqui_db::Location> {
    let known = ["sqlite:", "postgres://", "postgresql://"]
        .iter()
        .any(|scheme| text.starts_with(scheme));
    if !known {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, refused));
    }
    Ok(coqui_db::Location::parse(text)?)
}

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
                .postgres(POSTGRES_SCHEMA),
        )
        .seed(
            coqui_db::Text::new().shared(CLOCK_SEED),
            "SELECT count(*) FROM ai6_clock",
            CLOCK_ROWS,
        )
        .build()?)
}

/// A database a SQL Registry or roster is kept in, with its schema in place.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) struct Database {
    inner: coqui_db::Database,
    schema: coqui_db::Schema,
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
    /// Opens the database at `location_text` and brings its schema up to date. `refused` is
    /// the message for a location that is neither a SQLite file nor a PostgreSQL URL.
    pub(crate) fn open(
        location_text: &str,
        refused: &str,
        options: &SqlOptions,
    ) -> io::Result<Self> {
        let location = location(location_text, refused)?;
        let schema = schema_of(location.dialect())?;
        let mut builder = coqui_db::Database::builder(location)
            .settings(options.settings())
            .schema(schema.clone());
        if let Some(password) = options.password() {
            builder = builder.password(password);
        }
        Ok(Self {
            inner: builder.open()?,
            schema,
        })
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
