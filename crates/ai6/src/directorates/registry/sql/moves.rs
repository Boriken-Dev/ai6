//! Families moved from JSON text beside a few columns into tables of records, once, at the
//! first start of the build that keeps them so.
//!
//! The move is one write transaction: the clock row first, which every write of an earlier build
//! takes, then each family's rows read from the table that build wrote (`ai6_audit`), decoded
//! with the type that wrote them and inserted as records (`ai6_rec_audit`), then the old table
//! renamed (`ai6_kept_audit`) and the schema version written. However many processes start
//! together, the first to take the clock moves the rows and the others find the version. A row
//! that cannot be converted, or a process that dies on the way, leaves the database as it was,
//! with the earlier build able to open it.
//!
//! Each row is a statement or two, so a process far from its database would hold it for as long as
//! the link makes of that. Such a process waits for one beside the database to move the rows, and
//! moves them itself only when a person says so ([`SqlOptions::move_rows`](super::SqlOptions::move_rows)).
//!
//! The kept tables are what [`move_back`] starts from; the move of the next release drops them.

use std::collections::BTreeSet;
use std::io;
use std::time::{Duration, Instant};

use coqui_db::records::{AnyTable, Filter, Order, Query, Store, Table};
use guatiao::value::visit::FromWalk;

use super::db::{Database, Row, SCHEMA_VERSION, Tx, Value, schema_at, version_in};
use super::{audit, logbook, records_1, runs};

/// The last schema version whose families were all text.
const TEXT_VERSION: i64 = 2;

/// Rows read at a time, of the old tables and of the new.
const PAGE: usize = 1_000;

/// How long a statement of the move, a wait for another process's move and a pause between two
/// statements may take: a Station's own timeouts are a share of its lease, and a large table
/// takes longer to move than that.
const PATIENCE: Duration = Duration::from_secs(3_600);

/// How many statements a row takes to move.
const STATEMENTS: u32 = 2;

/// The longest a statement takes to a database on the same host or network, on a busy one too.
const BESIDE: Duration = Duration::from_millis(5);

/// How long a process that is not beside the database may hold it to move its rows.
const SHORT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 60 });

/// How often a process that waits for another's move looks whether it is done.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 5_000 });

/// How often a move says how far it is. Each row is a round trip or two, so a process far from
/// the database moves few.
const PROGRESS: Duration = Duration::from_secs(20);

/// One family that moved.
pub(super) struct Family {
    /// The table of text rows, as the earlier builds name it.
    pub(super) old: &'static str,
    /// The name the old table is kept under.
    pub(super) kept: &'static str,
    /// The old table's key, a text column, then the other columns [`check`](Self::check) and
    /// [`take_in`](Self::take_in) read.
    pub(super) columns: &'static [&'static str],
    /// The name of the table of records.
    pub(super) records: &'static str,
    /// The table of records.
    pub(super) table: fn() -> &'static dyn AnyTable,
    /// Reads an old row and says why it cannot be a record.
    pub(super) check: fn(&Row) -> io::Result<()>,
    /// Inserts the records of an old row and answers how many.
    pub(super) take_in: fn(&mut Tx<'_>, &Row) -> io::Result<u64>,
    /// Brings the old table, still under its kept name, up to date with the records.
    pub(super) give_back: fn(&mut Tx<'_>, revision: i64) -> io::Result<()>,
}

/// The families of schema version 3, in the order they move.
const FAMILIES: &[Family] = &[audit::FAMILY, logbook::FAMILY, runs::FAMILY];

/// Empties the table of records of each family.
fn empty(tx: &mut Tx<'_>) -> io::Result<()> {
    let records = tx.records()?;
    records.delete_all(&audit::TABLE)?;
    records.delete_all(&logbook::TABLE)?;
    records.delete_all(&runs::TABLE)?;
    Ok(())
}

/// `settings` with the timeouts of a move.
pub(super) fn patient(mut settings: coqui_db::Settings) -> coqui_db::Settings {
    settings.statement_timeout = PATIENCE;
    settings.lock_timeout = PATIENCE;
    settings.idle_in_transaction_timeout = PATIENCE;
    settings.busy_timeout = PATIENCE;
    settings.pool_size = 1;
    settings
}

/// A move this process leaves to one nearer the database.
#[derive(Debug, PartialEq, Eq)]
struct Far {
    rows: u64,
    statement: Duration,
    takes: Duration,
}

impl Far {
    /// `None` for a process that may move `rows` when a statement of its own takes `statement`.
    fn of(rows: u64, statement: Duration) -> Option<Self> {
        let takes = statement
            .saturating_mul(STATEMENTS)
            .saturating_mul(u32::try_from(rows).unwrap_or(u32::MAX));
        (statement > BESIDE && takes > SHORT).then_some(Self {
            rows,
            statement,
            takes,
        })
    }

    /// Measures the statements of `database`, which holds rows to move.
    fn measure(database: &coqui_db::Database) -> io::Result<Option<Self>> {
        if database.dialect() != coqui_db::Dialect::Postgres {
            return Ok(None);
        }
        let mut statement = Duration::MAX;
        // The first may open the connection; the shortest is the link's.
        for _ in 0..5 {
            let asked = Instant::now();
            database.read_one("SELECT 1", &[])?;
            statement = statement.min(asked.elapsed());
        }
        if statement <= BESIDE {
            return Ok(None);
        }
        let held = tables(database)?;
        let mut rows = 0;
        for family in FAMILIES.iter().filter(|family| held.contains(family.old)) {
            let counted =
                database.read_one(&format!("SELECT count(*) FROM {}", family.old), &[])?;
            rows += counted
                .first()
                .map_or(Ok(0), |row| row.int(0))?
                .unsigned_abs();
        }
        Ok(Self::of(rows, statement))
    }
}

impl std::fmt::Display for Far {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the database is of an earlier schema and this process is far from it: a statement \
             takes {} ms, so moving its {} rows from here would hold it for about {} minutes. \
             Start a Station or the gateway of this build beside the database, which moves them, \
             or run `ai6 registry move` to move them from here",
            self.statement.as_millis(),
            self.rows,
            self.takes.as_secs().div_ceil(60),
        )
    }
}

/// Waits until `moved` says another process moved the rows, for as long as `patience`.
fn wait_for_another(
    far: &Far,
    patience: Duration,
    moved: impl Fn() -> io::Result<bool>,
) -> io::Result<()> {
    let started = Instant::now();
    tracing::warn!("{far}; waiting up to {} minutes", patience.as_secs() / 60);
    while !moved()? {
        if started.elapsed() >= patience {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "{far}. Nobody did within {} minutes",
                    patience.as_secs() / 60
                ),
            ));
        }
        std::thread::sleep(LOOK);
    }
    tracing::info!(
        waited_seconds = started.elapsed().as_secs_f64(),
        "another process moved the rows"
    );
    Ok(())
}

/// Moves the rows of an earlier schema, when the database `builder` names holds one; a process far
/// from it moves them only when `anywhere` says so, and else waits for another to.
pub(super) fn run(
    dialect: coqui_db::Dialect,
    settings: coqui_db::Settings,
    builder: &dyn Fn(coqui_db::Settings) -> coqui_db::DatabaseBuilder,
    anywhere: bool,
) -> io::Result<()> {
    let settings = patient(settings);
    let schema = schema_at(dialect, SCHEMA_VERSION)?;
    let stored = |database: &coqui_db::Database| {
        database.read(|tx| -> coqui_db::Result<Option<i64>> {
            let present = schema.objects_present(tx)?;
            if present.contains(schema.version_table()) {
                schema.stored_version(tx).map(Some)
            } else {
                Ok(None)
            }
        })
    };
    let database = builder(settings.clone()).open()?;
    match stored(&database)? {
        Some(version) if version < SCHEMA_VERSION => {}
        // A new database is made in the shape of this build; a newer one is refused by its open.
        _ => return Ok(()),
    }
    if !anywhere && let Some(far) = Far::measure(&database)? {
        return wait_for_another(&far, PATIENCE, || {
            Ok(stored(&database)?.is_some_and(|version| version >= SCHEMA_VERSION))
        });
    }
    drop(database);
    tracing::info!(
        "the database is of an earlier schema: moving its rows to this build's tables, or waiting \
         up to an hour for the process that does"
    );
    let text = match builder(settings)
        .schema(schema_at(dialect, TEXT_VERSION)?)
        .open()
    {
        Ok(database) => database,
        // Another process moved the rows since the version was read.
        Err(error) if error.kind() == coqui_db::ErrorKind::SchemaNewer => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    move_in(&Database::moving(
        Store::with_database(text, &records_1()?)?,
        dialect,
    )?)
}

/// Whether the database holds a table of this name.
fn holds(tx: &mut Tx<'_>, postgres: bool, table: &str) -> io::Result<bool> {
    let sql = if postgres {
        "SELECT 1 FROM pg_catalog.pg_tables \
         WHERE schemaname = current_schema() AND tablename::text = $1"
    } else {
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = $1"
    };
    Ok(tx.query_opt(sql, &[table.into()])?.is_some())
}

/// The names of the tables `database` holds.
fn tables(database: &coqui_db::Database) -> io::Result<BTreeSet<String>> {
    let named = if database.dialect() == coqui_db::Dialect::Postgres {
        "SELECT tablename::text FROM pg_catalog.pg_tables WHERE schemaname = current_schema()"
    } else {
        "SELECT name FROM sqlite_master WHERE type = 'table'"
    };
    Ok(database
        .read_one(named, &[])?
        .iter()
        .map(|row| row.text(0))
        .collect::<coqui_db::Result<_>>()?)
}

/// The kept tables the database holds: all of them after a move, none in a database this build
/// made.
pub(super) fn kept(database: &Database) -> io::Result<Vec<&'static str>> {
    let held = tables(database.inner())?;
    Ok(FAMILIES
        .iter()
        .map(|family| family.kept)
        .filter(|kept| held.contains(*kept))
        .collect())
}

/// Takes the row every writer of an earlier build takes first, so none is between its read and
/// its write while this transaction runs.
fn take_clock(tx: &mut Tx<'_>) -> io::Result<i64> {
    tx.query_opt(
        "UPDATE ai6_clock SET revision = revision + 1 WHERE name = 'registry' RETURNING revision",
        &[],
    )?
    .ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "the registry clock row is missing",
        )
    })?
    .int(0)
}

/// Every row of `table`, in pages by its key, a text column named first in `columns`.
fn each_row(
    tx: &mut Tx<'_>,
    table: &str,
    columns: &[&str],
    mut each: impl FnMut(&mut Tx<'_>, &Row) -> io::Result<()>,
) -> io::Result<()> {
    let (key, columns) = (columns[0], columns.join(", "));
    let first = format!("SELECT {columns} FROM {table} ORDER BY {key} LIMIT $1");
    let next = format!("SELECT {columns} FROM {table} WHERE {key} > $2 ORDER BY {key} LIMIT $1");
    let mut page = tx.query(&first, &[PAGE.into()])?;
    while let Some(last) = page.last() {
        let last = last.text(0)?;
        for row in &page {
            each(tx, row)?;
        }
        if page.len() < PAGE {
            break;
        }
        page = tx.query(&next, &[PAGE.into(), last.into()])?;
    }
    Ok(())
}

/// What a row that cannot move is refused with: the table, the row's key and the reason, which
/// names fields and never quotes the record.
fn refused(table: &str, row: &Row, reason: &io::Error) -> io::Error {
    let key = row.text(0).unwrap_or_default();
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "the row keyed {key:?} of {table} cannot be moved to this build's tables: {reason}. \
             Nothing was changed: the build that ran before opens this database as it did; mend \
             or remove the row, then start this build again"
        ),
    )
}

/// What a move that `error` ended at `row` is refused with: the row is named as the reason only
/// when it is, so nobody removes one because a connection was lost or a disk was full.
fn stopped(family: &Family, row: &Row, error: &io::Error) -> io::Error {
    if let Err(reason) = (family.check)(row) {
        return refused(family.old, row, &reason);
    }
    io::Error::new(
        error.kind(),
        format!(
            "the database ended the move of its rows to this build's tables, at the row keyed \
             {:?} of {}, which itself can move: {error}. Nothing was changed: the build that ran \
             before opens this database as it did; see to the database, then start this build again",
            row.text(0).unwrap_or_default(),
            family.old,
        ),
    )
}

/// Names the count of rows after which a test's process stops in the middle of a move, to be
/// killed there.
#[cfg(test)]
pub(super) const PAUSE_AT: &str = "AI6_TEST_MOVE_PAUSE_AT";

#[cfg(test)]
fn pause(rows: u64) {
    if std::env::var(PAUSE_AT).is_ok_and(|at| at == rows.to_string()) {
        println!("paused after {rows} rows");
        std::thread::sleep(Duration::from_secs(120));
    }
}

fn move_in(database: &Database) -> io::Result<()> {
    let postgres = database.is_postgres();
    let started = Instant::now();
    database.write_records(|tx| {
        take_clock(tx)?;
        if version_in(tx)? >= SCHEMA_VERSION {
            tracing::info!(
                waited_seconds = started.elapsed().as_secs_f64(),
                "another process moved the rows"
            );
            return Ok(());
        }
        let mut renames = Vec::new();
        let mut said = Instant::now();
        let tables: Vec<&dyn AnyTable> = FAMILIES.iter().map(|family| (family.table)()).collect();
        tx.records()?.hold(&tables)?;
        for family in FAMILIES {
            // A database can lack a table its version should hold; there is nothing to move then.
            if !holds(tx, postgres, family.old)? {
                continue;
            }
            let (mut rows, mut records) = (0_u64, 0_u64);
            each_row(tx, family.old, family.columns, |tx, row| {
                records +=
                    (family.take_in)(tx, row).map_err(|error| stopped(family, row, &error))?;
                rows += 1;
                #[cfg(test)]
                pause(rows);
                if said.elapsed() >= PROGRESS {
                    said = Instant::now();
                    tracing::info!(table = family.old, rows, "moving to this build's tables");
                }
                Ok(())
            })?;
            let held = tx
                .query_opt(&format!("SELECT count(*) FROM {}", family.old), &[])?
                .map_or(Ok(0), |row| row.int(0))?;
            if u64::try_from(held).ok() != Some(rows) {
                return Err(io::Error::other(format!(
                    "{} holds {held} rows and {rows} were read: nothing was changed",
                    family.old
                )));
            }
            renames.push(format!(
                "ALTER TABLE {} RENAME TO {}",
                family.old, family.kept
            ));
            tracing::info!(
                table = family.old,
                kept_as = family.kept,
                rows,
                records,
                seconds = started.elapsed().as_secs_f64(),
                "moved to this build's tables"
            );
        }
        tracing::info!("renaming the old tables, once nothing reads them (a dump does)");
        // Last and together: on PostgreSQL a rename shuts out every reader of the table until the
        // transaction ends, a running `pg_dump` among them.
        for rename in renames {
            tx.execute(&rename, &[])?;
        }
        if postgres {
            // Without statistics on the new tables PostgreSQL reads all of one for what an index
            // answers, until its own housekeeping comes by.
            for family in FAMILIES {
                tx.execute(&format!("ANALYZE {}", family.records), &[])?;
            }
        }
        tx.execute(
            "INSERT INTO ai6_schema (version) VALUES ($1)",
            &[SCHEMA_VERSION.into()],
        )?;
        Ok(())
    })
}

/// A row an earlier build kept that this one cannot move.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmovableRow {
    /// The table that holds it.
    pub table: String,
    /// Its key.
    pub key: String,
    /// Why it cannot move; it names fields and never quotes the record.
    pub reason: String,
}

/// The rows the first start of this build moves ([`SqlOptions::rows_to_move`](super::SqlOptions::rows_to_move)).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowsToMove {
    /// How many there are.
    pub rows: u64,
    /// The first of those the start would stop at.
    pub unmovable: Vec<UnmovableRow>,
}

/// Reads every row an open of this build would move, naming at most `most` of those it would stop
/// at; writes nothing.
pub(super) fn check(database: &Database, most: usize) -> io::Result<RowsToMove> {
    let postgres = database.is_postgres();
    database.read(|tx| {
        let mut to_move = RowsToMove::default();
        for family in FAMILIES {
            if !holds(tx, postgres, family.old)? {
                continue;
            }
            each_row(tx, family.old, family.columns, |_, row| {
                to_move.rows += 1;
                if let Err(error) = (family.check)(row)
                    && to_move.unmovable.len() < most
                {
                    to_move.unmovable.push(UnmovableRow {
                        table: family.old.to_owned(),
                        key: row.text(0)?,
                        reason: error.to_string(),
                    });
                }
                Ok(())
            })?;
        }
        Ok(to_move)
    })
}

/// Undoes the move, for the build that ran before: the kept tables are brought up to date with
/// the records, take their names back, and the schema is version 2 again. Every process of this
/// build must be stopped.
pub(super) fn move_back(database: &Database) -> io::Result<()> {
    let postgres = database.is_postgres();
    database.write_records(|tx| {
        let revision = take_clock(tx)?;
        if version_in(tx)? < SCHEMA_VERSION {
            return Ok(());
        }
        let tables: Vec<&dyn AnyTable> = FAMILIES.iter().map(|family| (family.table)()).collect();
        tx.records()?.hold(&tables)?;
        for family in FAMILIES {
            if !holds(tx, postgres, family.kept)? {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "this database holds no {}: it was made by this build, or a later one \
                         dropped the table, and there is nothing to move back to",
                        family.kept
                    ),
                ));
            }
            (family.give_back)(tx, revision)?;
            tx.execute(
                &format!("ALTER TABLE {} RENAME TO {}", family.kept, family.old),
                &[],
            )?;
        }
        empty(tx)?;
        tx.execute(
            "DELETE FROM ai6_schema WHERE version > $1",
            &[TEXT_VERSION.into()],
        )?;
        if version_in(tx)? < TEXT_VERSION {
            tx.execute(
                "INSERT INTO ai6_schema (version) VALUES ($1)",
                &[TEXT_VERSION.into()],
            )?;
        }
        Ok(())
    })
}

/// How a table of one record a row is given back.
pub(super) struct GiveBack<'a, T: 'static> {
    pub(super) table: &'static Table<T>,
    /// The kept table, its key column and its text column.
    pub(super) kept: (&'static str, &'static str, &'static str),
    pub(super) key: fn(&T) -> &str,
    /// Whether the kept text says what the record says.
    pub(super) same: fn(&str, &T) -> bool,
    /// Writes the record over the kept row of its key, or as a new one.
    pub(super) write: &'a dyn Fn(&mut Tx<'_>, &T) -> io::Result<()>,
}

impl<T: FromWalk> GiveBack<'_, T> {
    /// Writes the records the kept table lacks or holds otherwise, and removes the rows whose
    /// record is gone. A row whose record did not change keeps its text.
    pub(super) fn run(&self, tx: &mut Tx<'_>) -> io::Result<()> {
        let (kept, key, text) = self.kept;
        let order = Order::by_key();
        let mut cursor: Option<Vec<Value>> = None;
        loop {
            let mut query = Query::table(self.table);
            if let Some(cursor) = &cursor {
                query = query.filter(Filter::past(&order, cursor));
            }
            let page = tx
                .records()?
                .rows(self.table, &query.order(order.clone()).limit(PAGE as u64))?;
            let Some(last) = page.last() else { break };
            cursor = Some(last.key.clone());
            let marks: Vec<String> = (1..=page.len()).map(|n| format!("${n}")).collect();
            let keys: Vec<Value> = page
                .iter()
                .map(|stored| Value::from((self.key)(&stored.row)))
                .collect();
            let texts: std::collections::HashMap<String, String> = tx
                .query(
                    &format!(
                        "SELECT {key}, {text} FROM {kept} WHERE {key} IN ({})",
                        marks.join(", ")
                    ),
                    &keys,
                )?
                .iter()
                .map(|row| Ok((row.text(0)?, row.text(1)?)))
                .collect::<io::Result<_>>()?;
            for stored in &page {
                let held = texts.get((self.key)(&stored.row));
                if !held.is_some_and(|text| (self.same)(text, &stored.row)) {
                    (self.write)(tx, &stored.row)?;
                }
            }
        }
        let records = self.table.name();
        let record_key = self
            .table
            .key_columns()
            .next()
            .map_or("id", coqui_db::records::Column::name);
        tx.execute(
            &format!(
                "DELETE FROM {kept} WHERE NOT EXISTS \
                 (SELECT 1 FROM {records} WHERE {records}.{record_key} = {kept}.{key})"
            ),
            &[],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_is_left_to_another_process_by_its_link_and_its_length() {
        let far = |rows, millis| Far::of(rows, Duration::from_millis(millis));
        assert_eq!(far(5_000_000, 5), None, "beside the database, however many");
        assert_eq!(far(3, 300), None, "far from it, a moment's work");
        let said = far(2_105, 300).unwrap().to_string();
        for part in [
            "300 ms",
            "2105 rows",
            "22 minutes",
            "beside",
            "ai6 registry move",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
    }

    #[test]
    fn a_wait_ends_with_the_move_and_says_who_should_move_when_nobody_does() {
        let far = Far::of(1_000_000, Duration::from_millis(300)).unwrap();
        let looks = std::cell::Cell::new(0);
        wait_for_another(&far, PATIENCE, || {
            looks.set(looks.get() + 1);
            Ok(looks.get() == 3)
        })
        .unwrap();
        assert_eq!(looks.get(), 3);
        let ended = wait_for_another(&far, Duration::ZERO, || Ok(false)).unwrap_err();
        assert_eq!(ended.kind(), io::ErrorKind::TimedOut);
        assert!(ended.to_string().contains("ai6 registry move"), "{ended}");
    }
}
