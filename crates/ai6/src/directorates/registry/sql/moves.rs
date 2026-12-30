//! Families moved from JSON text beside a few columns into tables of records, once, at the
//! first start of the build that keeps them so. Each schema version from 3 on moved some; a
//! database that skipped a version moves all of those it still keeps as text.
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
//! The kept tables are what [`move_back`] starts from. The move of a later version drops them, in
//! its own transaction, so the way back is always to the build the database came from.

use std::collections::BTreeSet;
use std::io;
use std::time::{Duration, Instant};

use coqui_db::records::{AnyTable, Filter, Order, Query, RecordSchema, Store, Table};
use guatiao::value::visit::FromWalk;

use super::db::{Database, Row, SCHEMA_VERSION, Tx, Value, schema_at, version_in};
use super::{
    access_tokens, account_logins, accounts, agents, api_keys, approvals, assistant_log, audit,
    brief_rows, cables, charges, contexts, final_reports, holds, ledgers, lifetimes, logbook,
    login_reach, mission_book, mission_waits, proposals, quarantines, records_1, records_2,
    records_3, records_4, records_5, records_account_logins, records_lifetimes,
    records_login_reach, records_mission_waits, records_referrals, records_stops, referrals,
    report_rows, runs, sleepers, source_cursors, stops, timeline, usage,
};

/// The last schema version whose families were all text.
const TEXT_VERSION: i64 = 2;

/// Rows read at a time, of the old tables and of the new.
const PAGE: usize = 1_000;

/// Bytes of old rows read at a time: a row can hold a whole conversation, so a page is read in
/// parts of no more than this, a larger row alone.
const HELD: i64 = 1 << 20;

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

/// How long a start waits for other processes that open the database.
const OTHERS: Duration = Duration::from_secs(600);

/// A table of records, which is made when it is first asked for.
type TableOf = fn() -> &'static dyn AnyTable;

/// One family that moved.
pub(super) struct Family {
    /// The table of text rows, as the earlier builds name it.
    pub(super) old: &'static str,
    /// The name the old table is kept under.
    pub(super) kept: &'static str,
    /// The old table's key, text and whole-number columns, which a row read starts with.
    pub(super) key: &'static [&'static str],
    /// The columns after the key that [`check`](Self::check) and [`take_in`](Self::take_in) read.
    pub(super) columns: &'static [&'static str],
    /// The name of the table of records.
    pub(super) records: &'static str,
    /// The table of records.
    pub(super) table: TableOf,
    /// The tables of records that hold the lists in its rows, by name.
    pub(super) beside: &'static [(&'static str, TableOf)],
    /// Reads an old row and says why it cannot be a record.
    pub(super) check: fn(&Row) -> io::Result<()>,
    /// Inserts the records of an old row and answers how many.
    pub(super) take_in: fn(&mut Tx<'_>, &Row) -> io::Result<u64>,
    /// Brings the old table, still under its kept name, up to date with the records.
    pub(super) give_back: fn(&mut Tx<'_>, revision: i64) -> io::Result<()>,
}

/// The schema version that moved the access tokens.
const TOKENS_VERSION: i64 = 5;

/// The families each schema version moved, in the order they move.
const MOVES: &[(i64, &[Family])] = &[
    (3, &[audit::FAMILY, logbook::FAMILY, runs::FAMILY]),
    (
        4,
        &[
            approvals::FAMILY,
            approvals::CLASSES,
            final_reports::FAMILY,
            charges::FAMILY,
        ],
    ),
    (
        5,
        &[
            usage::FAMILY,
            timeline::FAMILY,
            assistant_log::FAMILY,
            contexts::FAMILY,
            ledgers::FAMILY,
            ledgers::LINES,
            access_tokens::FAMILY,
            cables::FAMILY,
            cables::QUOTAS,
            report_rows::FAMILY,
            report_rows::VERSIONS,
            report_rows::LINKS,
            report_rows::SOURCES,
            report_rows::CLEARANCES,
            quarantines::FAMILY,
            quarantines::INCIDENTS,
            agents::FAMILY,
            holds::FAMILY,
            api_keys::FAMILY,
            sleepers::FAMILY,
        ],
    ),
    (
        6,
        &[
            brief_rows::FAMILY,
            brief_rows::LEASES,
            mission_book::FAMILY,
            mission_book::COUNTER_FAMILY,
            mission_book::TOMBSTONE_FAMILY,
            proposals::FAMILY,
            source_cursors::FAMILY,
        ],
    ),
    (7, &[accounts::FAMILY]),
];

impl Family {
    /// Its tables of records.
    fn tables(&self) -> impl Iterator<Item = &'static dyn AnyTable> {
        std::iter::once((self.table)()).chain(self.beside.iter().map(|(_, table)| table()))
    }
}

/// Every family, with the version that moved it.
fn families() -> impl Iterator<Item = (i64, &'static Family)> {
    MOVES
        .iter()
        .flat_map(|(version, families)| families.iter().map(move |family| (*version, family)))
}

/// The families that a database of schema `version` still keeps as text.
fn families_after(version: i64) -> impl Iterator<Item = &'static Family> {
    families()
        .filter(move |(moved, _)| *moved > version)
        .map(|(_, family)| family)
}

/// Empties the tables of records of the families [`families_after`] `version`.
fn empty(tx: &mut Tx<'_>, version: i64) -> io::Result<()> {
    let records = tx.records()?;
    if version < 3 {
        records.delete_all(&audit::TABLE)?;
        records.delete_all(&logbook::TABLE)?;
        records.delete_all(&runs::TABLE)?;
    }
    if version < 4 {
        records.delete_all(&approvals::TABLE)?;
        records.delete_all(&approvals::CLASS_TABLE)?;
        records.delete_all(&final_reports::TABLE)?;
        records.delete_all(&charges::TABLE)?;
    }
    if version < 5 {
        records.delete_all(&usage::TABLE)?;
        records.delete_all(&timeline::TABLE)?;
        records.delete_all(&assistant_log::TABLE)?;
        records.delete_all(&contexts::TABLE)?;
        records.delete_all(&ledgers::TABLE)?;
        records.delete_all(&ledgers::LINE_TABLE)?;
        records.delete_all(&access_tokens::TABLE)?;
        records.delete_all(&cables::TABLE)?;
        records.delete_all(&cables::RECIPIENTS)?;
        records.delete_all(&cables::QUOTA_TABLE)?;
        records.delete_all(&report_rows::TABLE)?;
        records.delete_all(&report_rows::VERSION_TABLE)?;
        records.delete_all(&report_rows::LINK_TABLE)?;
        records.delete_all(&report_rows::SOURCE_TABLE)?;
        records.delete_all(&report_rows::CLEARANCE_TABLE)?;
        records.delete_all(&quarantines::TABLE)?;
        records.delete_all(&quarantines::INCIDENT_TABLE)?;
        records.delete_all(&agents::TABLE)?;
        records.delete_all(&holds::TABLE)?;
        records.delete_all(&api_keys::TABLE)?;
        records.delete_all(&sleepers::TABLE)?;
    }
    if version < 6 {
        records.delete_all(&brief_rows::TABLE)?;
        records.delete_all(&brief_rows::TRANSCRIPTS)?;
        records.delete_all(&mission_book::IDS)?;
        records.delete_all(&mission_book::COUNTERS)?;
        records.delete_all(&mission_book::TOMBSTONES)?;
        records.delete_all(&proposals::TABLE)?;
        records.delete_all(&source_cursors::TABLE)?;
    }
    if version < 7 {
        accounts::empty(tx)?;
    }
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
        for family in families_after(TEXT_VERSION).filter(|family| held.contains(family.old)) {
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
    // A new database is made in the shape of this build; a newer one is refused by its open.
    let Some(mut from) = stored(&database)?.filter(|version| *version < SCHEMA_VERSION) else {
        return Ok(());
    };
    if !anywhere && let Some(far) = Far::measure(&database)? {
        return wait_for_another(&far, PATIENCE, || {
            Ok(stored(&database)?.is_some_and(|version| version >= SCHEMA_VERSION))
        });
    }
    tracing::info!(
        "the database is of an earlier schema: moving its rows to this build's tables, or waiting \
         up to an hour for the process that does"
    );
    let text = loop {
        match builder(settings.clone())
            .schema(schema_at(dialect, from.max(TEXT_VERSION))?)
            .open()
        {
            Ok(database) => break database,
            // Another process moved rows since the version was read: this build's, or an earlier
            // one's, which leaves some to move.
            Err(error) if error.kind() == coqui_db::ErrorKind::SchemaNewer => {
                match stored(&database)? {
                    Some(version) if version > from && version < SCHEMA_VERSION => from = version,
                    _ => return Ok(()),
                }
            }
            Err(error) => return Err(error.into()),
        }
    };
    drop(database);
    move_in(&Database::moving(store_over(text)?, dialect)?)
}

/// The tables that came without a schema version of their own, each with its record schema, in the
/// order they came: a reader of a database no start of this build has opened may lack the last.
fn later_schemas() -> io::Result<[(&'static str, RecordSchema); 6]> {
    Ok([
        (stops::TABLE_NAME, records_stops()?),
        (lifetimes::TABLE_NAME, records_lifetimes()?),
        (account_logins::TABLE_NAME, records_account_logins()?),
        (mission_waits::TABLE_NAME, records_mission_waits()?),
        (referrals::TABLE_NAME, records_referrals()?),
        (login_reach::TABLE_NAME, records_login_reach()?),
    ])
}

/// The record schemas of every version, in the order a database is given them, without those of
/// the tables it `lacks`: the first is the store's own ([`Store::schema`]), and the
/// [`later_schemas`] are the last.
fn schemas_without(lacks: &[&str]) -> io::Result<Vec<RecordSchema>> {
    let mut schemas = vec![
        records_1()?,
        records_2()?,
        records_3()?,
        records_4()?,
        records_5()?,
        accounts::SEATS.schema().clone(),
    ];
    schemas.extend(
        later_schemas()?
            .into_iter()
            .filter(|(table, _)| !lacks.contains(table))
            .map(|(_, schema)| schema),
    );
    Ok(schemas)
}

/// The tables of [`later_schemas`] that `database` does not hold.
pub(super) fn lacking(database: &Database) -> io::Result<Vec<&'static str>> {
    let held = tables(database.inner())?;
    Ok(later_schemas()?
        .into_iter()
        .map(|(table, _)| table)
        .filter(|table| !held.contains(*table))
        .collect())
}

/// A store over `database` of `schemas`, opened with one question to the bookkeeping.
fn store_of(database: coqui_db::Database, schemas: &[RecordSchema]) -> coqui_db::Result<Store> {
    let schemas: Vec<&RecordSchema> = schemas.iter().collect();
    Store::with_schemas(database, &schemas)
}

/// The tables of records of every version over `database`, made where they are missing.
pub(super) fn store_over(database: coqui_db::Database) -> io::Result<Store> {
    store_without(database, &[])
}

/// [`store_over`] for a handle that only reads a database no start of this build has opened yet,
/// without the tables it `lacks`.
pub(super) fn store_without(database: coqui_db::Database, lacks: &[&str]) -> io::Result<Store> {
    Ok(store_of(database, &schemas_without(lacks)?)?)
}

/// As [`store_over`] over what `open` opens, waiting for other processes that open the database.
pub(super) fn store_after_others(
    open: impl Fn() -> coqui_db::Result<coqui_db::Database>,
) -> io::Result<Store> {
    let schemas = schemas_without(&[])?;
    after_others(OTHERS, || store_of(open()?, &schemas))
}

/// Runs `step` of an open, again while a wait in it runs out, for as long as `patience`. A process
/// that opens a PostgreSQL database holds a lock while it looks at the tables of one version,
/// which is minutes for one far from it, and a statement's own limit is seconds.
fn after_others<T>(
    patience: Duration,
    mut step: impl FnMut() -> coqui_db::Result<T>,
) -> io::Result<T> {
    let started = Instant::now();
    let mut said = false;
    loop {
        match step() {
            Err(error)
                if error.kind() == coqui_db::ErrorKind::TimedOut
                    && started.elapsed() < patience =>
            {
                if !said {
                    tracing::warn!(
                        "the database did not answer in time, as while another process opens it: \
                         trying again for up to {} minutes",
                        patience.as_secs() / 60
                    );
                }
                said = true;
            }
            done => return Ok(done?),
        }
    }
}

/// Whether the database holds a table of this name.
pub(super) fn holds(tx: &mut Tx<'_>, postgres: bool, table: &str) -> io::Result<bool> {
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

/// The kept tables the database holds: those of the families its last move moved, none in a
/// database this build made.
pub(super) fn kept(database: &Database) -> io::Result<Vec<&'static str>> {
    let held = tables(database.inner())?;
    Ok(families()
        .map(|(_, family)| family.kept)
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

/// `$from` to the parameter `count` further, for a list of values.
fn marks(from: usize, count: usize) -> String {
    let marks: Vec<String> = (from..from + count).map(|n| format!("${n}")).collect();
    marks.join(", ")
}

/// The parts of the key `row` starts with.
fn key_of(family: &Family, row: &Row) -> io::Result<Vec<Value>> {
    (0..family.key.len()).map(|part| row.value(part)).collect()
}

/// Every row of `family`'s old table, in the order of its key. A page of keys is read with the
/// size of each row, then the rows in parts of [`HELD`] bytes.
fn each_row(
    tx: &mut Tx<'_>,
    family: &Family,
    mut each: impl FnMut(&mut Tx<'_>, &Row) -> io::Result<()>,
) -> io::Result<()> {
    let table = family.old;
    let key = family.key.join(", ");
    let columns = [family.key, family.columns].concat().join(", ");
    let size = if family.columns.is_empty() {
        "0".to_owned()
    } else {
        let sizes: Vec<String> = family
            .columns
            .iter()
            .map(|column| format!("coalesce(octet_length(CAST({column} AS TEXT)), 0)"))
            .collect();
        sizes.join(" + ")
    };
    let width = family.key.len();
    let first = format!("SELECT {key}, {size} FROM {table} ORDER BY {key} LIMIT $1");
    let next = format!(
        "SELECT {key}, {size} FROM {table} WHERE ({key}) > ({}) ORDER BY {key} LIMIT $1",
        marks(2, width)
    );
    let part = format!(
        "SELECT {columns} FROM {table} WHERE ({key}) >= ({}) AND ({key}) <= ({}) ORDER BY {key}",
        marks(1, width),
        marks(1 + width, width)
    );
    let mut page = tx.query(&first, &[PAGE.into()])?;
    while let Some(last) = page.last() {
        let last = key_of(family, last)?;
        let mut rest = page.as_slice();
        while let Some(from) = rest.first() {
            let mut held = 0;
            let mut count = 0;
            for row in rest {
                held += row.int(width)?;
                if count > 0 && held > HELD {
                    break;
                }
                count += 1;
            }
            let (these, after) = rest.split_at(count);
            rest = after;
            let mut ends = key_of(family, from)?;
            ends.extend(key_of(family, &these[count - 1])?);
            for row in tx.query(&part, &ends)? {
                each(tx, &row)?;
            }
        }
        if page.len() < PAGE {
            break;
        }
        let after: Vec<Value> = std::iter::once(PAGE.into()).chain(last).collect();
        page = tx.query(&next, &after)?;
    }
    Ok(())
}

/// The key of `row` as a refusal says it: each text quoted.
fn said_key(family: &Family, row: &Row) -> String {
    key_parts(family, row, |text| format!("{text:?}")).join(", ")
}

/// Each part of the key of `row`, a text one as `said` has it.
fn key_parts(family: &Family, row: &Row, said: fn(&str) -> String) -> Vec<String> {
    key_of(family, row)
        .unwrap_or_default()
        .iter()
        .map(|part| match part {
            Value::Text(text) => said(text),
            Value::Int(number) => number.to_string(),
            _ => "?".to_owned(),
        })
        .collect()
}

/// What a row that cannot move is refused with: the table, the row's key and the reason, which
/// names fields and never quotes the record.
fn refused(family: &Family, row: &Row, reason: &io::Error) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "the row keyed {} of {} cannot be moved to this build's tables: {reason}. Nothing was \
             changed: the build that ran before opens this database as it did; mend or remove the \
             row, then start this build again",
            said_key(family, row),
            family.old
        ),
    )
}

/// What a move that `error` ended at `row` is refused with: the row is named as the reason only
/// when it is, so nobody removes one because a connection was lost or a disk was full.
fn stopped(family: &Family, row: &Row, error: &io::Error) -> io::Error {
    if let Err(reason) = (family.check)(row) {
        return refused(family, row, &reason);
    }
    io::Error::new(
        error.kind(),
        format!(
            "the database ended the move of its rows to this build's tables, at the row keyed \
             {} of {}, which itself can move: {error}. Nothing was changed: the build that ran \
             before opens this database as it did; see to the database, then start this build again",
            said_key(family, row),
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
    database.write_any_version(|tx| {
        take_clock(tx)?;
        let from = version_in(tx)?;
        if from >= SCHEMA_VERSION {
            tracing::info!(
                waited_seconds = started.elapsed().as_secs_f64(),
                "another process moved the rows"
            );
            return Ok(());
        }
        let mut renames = Vec::new();
        let mut said = Instant::now();
        let tables: Vec<&dyn AnyTable> = families_after(from).flat_map(Family::tables).collect();
        tx.records()?.hold(&tables)?;
        for family in families_after(from) {
            // A database can lack a table its version should hold; there is nothing to move then.
            if !holds(tx, postgres, family.old)? {
                continue;
            }
            let (mut rows, mut records) = (0_u64, 0_u64);
            each_row(tx, family, |tx, row| {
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
        if !postgres {
            report_rows::drop_old_search(tx)?;
        }
        for dropped in dropped_from(tx, postgres, from)? {
            tx.execute(&format!("DROP TABLE {}", dropped.table), &[])?;
            tracing::info!(
                table = dropped.table,
                rows = dropped.rows,
                "dropped the table an earlier move kept: its rows are in that build's tables"
            );
        }
        if postgres {
            // Without statistics on the new tables PostgreSQL reads all of one for what an index
            // answers, until its own housekeeping comes by.
            for family in families_after(from) {
                let beside = family.beside.iter().map(|(records, _)| *records);
                for records in std::iter::once(family.records).chain(beside) {
                    tx.execute(&format!("ANALYZE {records}"), &[])?;
                }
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

/// A table an earlier move kept, for a way back to the build before it, that the next move drops.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedTable {
    /// Its name.
    pub table: String,
    /// How many rows it holds. The same records, as they are now, are in the tables that move
    /// made.
    pub rows: u64,
}

/// The rows the first start of this build moves ([`SqlOptions::rows_to_move`](super::SqlOptions::rows_to_move)).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowsToMove {
    /// How many there are.
    pub rows: u64,
    /// The first of those the start would stop at.
    pub unmovable: Vec<UnmovableRow>,
    /// The tables the start drops: what an earlier move kept.
    pub drops: Vec<DroppedTable>,
}

/// The tables that moves up to schema `version` kept, which the move after them drops.
fn dropped_from(tx: &mut Tx<'_>, postgres: bool, version: i64) -> io::Result<Vec<DroppedTable>> {
    let mut dropped = Vec::new();
    for (_, family) in families().filter(|(moved, _)| *moved <= version) {
        if !holds(tx, postgres, family.kept)? {
            continue;
        }
        let rows = tx
            .query_opt(&format!("SELECT count(*) FROM {}", family.kept), &[])?
            .map_or(Ok(0), |row| row.int(0))?;
        dropped.push(DroppedTable {
            table: family.kept.to_owned(),
            rows: rows.unsigned_abs(),
        });
    }
    Ok(dropped)
}

/// Reads every row an open of this build would move from schema `version`, naming at most `most`
/// of those it would stop at, and the tables it would drop; writes nothing.
pub(super) fn check(database: &Database, version: i64, most: usize) -> io::Result<RowsToMove> {
    let postgres = database.is_postgres();
    database.read(|tx| {
        let mut to_move = RowsToMove {
            drops: dropped_from(tx, postgres, version)?,
            ..RowsToMove::default()
        };
        for family in families_after(version) {
            if !holds(tx, postgres, family.old)? {
                continue;
            }
            each_row(tx, family, |_, row| {
                to_move.rows += 1;
                if let Err(error) = (family.check)(row)
                    && to_move.unmovable.len() < most
                {
                    to_move.unmovable.push(UnmovableRow {
                        table: family.old.to_owned(),
                        key: key_parts(family, row, str::to_owned).join("/"),
                        reason: error.to_string(),
                    });
                }
                Ok(())
            })?;
        }
        Ok(to_move)
    })
}

/// The schema the database came from: the oldest one whose rows were all kept since. Fails when the
/// last move kept nothing here.
fn came_from(tx: &mut Tx<'_>, postgres: bool) -> io::Result<i64> {
    let mut from = SCHEMA_VERSION;
    for (version, families) in MOVES.iter().rev() {
        for family in *families {
            if holds(tx, postgres, family.kept)? {
                continue;
            }
            if from < SCHEMA_VERSION {
                return Ok(from);
            }
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "this database holds no {}: it was made by this build, or a later one dropped \
                     the table, and there is nothing to move back to",
                    family.kept
                ),
            ));
        }
        from = version - 1;
    }
    Ok(from)
}

/// Undoes the last move, for the build that ran before: the tables it kept are brought up to date
/// with the records, take their names back, and the schema is the version the database came from.
/// Every process of this build must be stopped.
pub(super) fn move_back(database: &Database) -> io::Result<()> {
    let postgres = database.is_postgres();
    database.write_any_version(|tx| {
        let revision = take_clock(tx)?;
        if version_in(tx)? < SCHEMA_VERSION {
            return Ok(());
        }
        let to = came_from(tx, postgres)?;
        let mut tables: Vec<&dyn AnyTable> = families_after(to).flat_map(Family::tables).collect();
        // The tokens keep their table on the way back to a schema that had it.
        if to >= TOKENS_VERSION {
            tables.push(&*access_tokens::TABLE);
        }
        tx.records()?.hold(&tables)?;
        access_tokens::forget_passkeys(tx)?;
        for family in families_after(to) {
            (family.give_back)(tx, revision)?;
            tx.execute(
                &format!("ALTER TABLE {} RENAME TO {}", family.kept, family.old),
                &[],
            )?;
        }
        empty(tx, to)?;
        tx.execute("DELETE FROM ai6_schema WHERE version > $1", &[to.into()])?;
        if version_in(tx)? < to {
            tx.execute("INSERT INTO ai6_schema (version) VALUES ($1)", &[to.into()])?;
        }
        forget_digests(tx, postgres)
    })
}

/// Has the next open of this build look at every table of records whole. The build that runs until
/// then knows no digest and clears none, and the tables this move emptied are nothing to it: one of
/// them removed or changed meanwhile would be taken for whole by the digest kept before.
fn forget_digests(tx: &mut Tx<'_>, postgres: bool) -> io::Result<()> {
    let column = if postgres {
        "SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema() \
         AND table_name = 'coqui_db_schema' AND column_name = 'digest'"
    } else {
        "SELECT 1 FROM pragma_table_info('coqui_db_schema') WHERE name = 'digest'"
    };
    if tx.query_opt(column, &[])?.is_some() {
        tx.execute("UPDATE coqui_db_schema SET digest = NULL", &[])?;
    }
    Ok(())
}

/// How a table of one record a row is given back.
pub(super) struct GiveBack<'a, T: 'static> {
    pub(super) table: &'static Table<T>,
    /// The kept table, its key, whose parts are text and in the order of the records' key, and its
    /// text column.
    pub(super) kept: (&'static str, &'static [&'static str], &'static str),
    /// Whether the kept text says what the record says.
    pub(super) same: fn(&str, &T) -> bool,
    /// Writes the record over the kept row of its key, or as a new one.
    pub(super) write: &'a dyn Fn(&mut Tx<'_>, &T) -> io::Result<()>,
}

impl<T: FromWalk> GiveBack<'_, T> {
    /// Writes the records the kept table lacks or holds otherwise, and removes the rows whose
    /// record is gone. A row whose record did not change keeps its text.
    pub(super) fn run(&self, tx: &mut Tx<'_>) -> io::Result<()> {
        self.run_by(tx, PAGE as u64)
    }

    /// As [`run`](Self::run), holding `page` records at a time.
    pub(super) fn run_by(&self, tx: &mut Tx<'_>, page: u64) -> io::Result<()> {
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
                .rows(self.table, &query.order(order.clone()).limit(page))?;
            let Some(last) = page.last() else { break };
            cursor = Some(last.key.clone());
            let asked: Vec<String> = (0..page.len())
                .map(|n| format!("({})", marks(1 + n * key.len(), key.len())))
                .collect();
            let columns = key.join(", ");
            let keys: Vec<Value> = page.iter().flat_map(|stored| stored.key.clone()).collect();
            let texts: std::collections::HashMap<Vec<String>, String> = tx
                .query(
                    &format!(
                        "SELECT {columns}, {text} FROM {kept} WHERE ({columns}) IN (VALUES {})",
                        asked.join(", ")
                    ),
                    &keys,
                )?
                .iter()
                .map(|row| {
                    let held = (0..key.len()).map(|part| row.text(part));
                    Ok((held.collect::<io::Result<_>>()?, row.text(key.len())?))
                })
                .collect::<io::Result<_>>()?;
            for stored in &page {
                let held = parts(&stored.key).and_then(|key| texts.get(&key));
                if !held.is_some_and(|text| (self.same)(text, &stored.row)) {
                    (self.write)(tx, &stored.row)?;
                }
            }
        }
        let records: Vec<&str> = self
            .table
            .key_columns()
            .map(|column| column.name())
            .collect();
        remove_gone(tx, (kept, key), (self.table.name(), &records))
    }
}

/// Removes the rows of the table `family` kept whose record is gone. The records' key has the names
/// of the kept table's.
pub(super) fn forget_gone(tx: &mut Tx<'_>, family: &Family) -> io::Result<()> {
    remove_gone(tx, (family.kept, family.key), (family.records, family.key))
}

/// Removes the rows of the table `kept` whose key no row of `records` has.
fn remove_gone(
    tx: &mut Tx<'_>,
    (kept, key): (&str, &[&str]),
    (records, record_key): (&str, &[&str]),
) -> io::Result<()> {
    let one: Vec<String> = record_key
        .iter()
        .zip(key)
        .map(|(record, key)| format!("{records}.{record} = {kept}.{key}"))
        .collect();
    tx.execute(
        &format!(
            "DELETE FROM {kept} WHERE NOT EXISTS (SELECT 1 FROM {records} WHERE {})",
            one.join(" AND ")
        ),
        &[],
    )?;
    Ok(())
}

/// The parts of a record's key, all of them text.
fn parts(key: &[Value]) -> Option<Vec<String>> {
    key.iter()
        .map(|part| match part {
            Value::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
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

    #[test]
    fn the_record_schemas_are_given_to_a_store_in_the_order_the_moves_need() {
        let names = |schemas: Vec<RecordSchema>| -> Vec<String> {
            schemas
                .iter()
                .map(|schema| schema.name().to_owned())
                .collect()
        };
        let all = names(schemas_without(&[]).unwrap());
        let later = [
            stops::TABLE_NAME,
            lifetimes::TABLE_NAME,
            account_logins::TABLE_NAME,
            mission_waits::TABLE_NAME,
            referrals::TABLE_NAME,
            login_reach::TABLE_NAME,
        ];
        let without = names(schemas_without(&later).unwrap());
        assert_eq!(all.len(), 12, "{all:?}");
        assert_eq!(all[0], "ai6_records_1", "the first is the store's own");
        assert_eq!(
            all[6..],
            [
                "ai6_records_stops",
                "ai6_records_lifetimes",
                "ai6_records_account_logins",
                "ai6_records_mission_waits",
                "ai6_records_referrals",
                "ai6_records_login_reach"
            ],
            "the tables a reader may find missing are the last"
        );
        assert_eq!(all[..6], without[..], "{all:?} against {without:?}");
        let mut sorted = all.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), all.len(), "a schema is given twice: {all:?}");
    }
}
