//! Each Mission's Run ledger in two tables of records: one row for its header and counters, one for
//! each line. A line keeps where it starts in all that was ever written to its ledger, so where a
//! ledger past its bound is cut is a look at an index and not a read of the ledger.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Query, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx};
use super::moves::{Family, forget_gone};
use super::rows::{count, instant, kept, seconds};
use super::{SqlRegistry, row_limit};
use crate::directorates::registry::ledgers::{LedgerWrite, RunLedger, RunLedgerStore, opens_turn};

/// The header and the counters of a [`RunLedger`] as the database keeps them.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct LedgerRow {
    mission: String,
    operation: String,
    updated_at: Timestamp,
    /// Lines the size bound dropped from the front.
    cut: i64,
    next_seq: i64,
    /// Bytes of every line ever written, each with its line feed.
    written: i64,
    /// One line of the history format, which is not AI6's.
    header: String,
}

/// A line of a [`RunLedger`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct LineRow {
    mission: String,
    seq: i64,
    /// Bytes of the lines ever written before it.
    start: i64,
    opens_turn: bool,
    /// One line of the history format, which is not AI6's.
    line: String,
}

pub(super) static TABLE: LazyLock<Table<LedgerRow>> = LazyLock::new(|| {
    Table::new::<LedgerRow>(FAMILY.records)
        .key(&["mission"])
        .native_timestamp("updated_at")
        .index(&["updated_at", "mission"])
});

pub(super) static LINE_TABLE: LazyLock<Table<LineRow>> = LazyLock::new(|| {
    Table::new::<LineRow>(LINES.records)
        .key(&["mission", "seq"])
        .index(&["mission", "opens_turn", "start"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_run_ledgers",
    kept: "ai6_kept_run_ledgers",
    key: &["mission"],
    columns: &[
        "operation",
        "header",
        "updated_micros",
        "cut",
        "next_seq",
        "bytes",
    ],
    records: "ai6_rec_run_ledgers",
    table: || &*TABLE,
    beside: &[],
    check: |row| old_ledger(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_ledger(row)?;
        tx.records()?.insert(&TABLE, &row)?;
        Ok(1)
    },
    give_back,
};

pub(super) const LINES: Family = Family {
    old: "ai6_run_ledger_lines",
    kept: "ai6_kept_run_ledger_lines",
    key: &["mission", "seq"],
    columns: &["line"],
    records: "ai6_rec_run_ledger_lines",
    table: || &*LINE_TABLE,
    beside: &[],
    check: |row| old_line(row, 0).map(|_| ()),
    take_in: |tx, row| {
        // A ledger's lines come one after the other, the first one kept at the start.
        let mission = row.text(0)?;
        let start = match tx.carried.take() {
            Some((of, start)) if of == mission => start,
            _ => 0,
        };
        let row = old_line(row, start)?;
        tx.carried = Some((mission, start + length(&row.line)));
        tx.records()?.insert(&LINE_TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        forget_gone(tx, &LINES)?;
        // A line never changes, so one the kept table has is as it was.
        tx.execute(
            "INSERT INTO ai6_kept_run_ledger_lines (mission, seq, line, revision) \
             SELECT r.mission, r.seq, r.line, $1 FROM ai6_rec_run_ledger_lines r \
             WHERE NOT EXISTS (SELECT 1 FROM ai6_kept_run_ledger_lines k \
             WHERE k.mission = r.mission AND k.seq = r.seq)",
            &[revision.into()],
        )?;
        Ok(())
    },
};

/// The bytes `line` takes in a ledger, its line feed among them.
fn length(line: &str) -> i64 {
    kept(line.len() as u64 + 1)
}

fn old_ledger(row: &Row) -> io::Result<LedgerRow> {
    let [cut, next_seq, written] = [row.int(4)?, row.int(5)?, row.int(6)?];
    for counted in [cut, next_seq, written] {
        count(counted)?;
    }
    #[expect(clippy::cast_precision_loss, reason = "the time as it was read before")]
    let updated_at = row.int(3)? as f64 / 1_000_000.0;
    Ok(LedgerRow {
        mission: row.text(0)?,
        operation: row.text(1)?,
        header: row.text(2)?,
        updated_at: instant(updated_at)?,
        cut,
        next_seq,
        // The lines kept start at nothing, so what they hold is all that was written.
        written,
    })
}

fn old_line(row: &Row, start: i64) -> io::Result<LineRow> {
    let line = row.text(2)?;
    Ok(LineRow {
        mission: row.text(0)?,
        seq: row.int(1)?,
        start,
        opens_turn: opens_turn(&line),
        line,
    })
}

fn give_back(tx: &mut Tx<'_>, revision: i64) -> io::Result<()> {
    forget_gone(tx, &FAMILY)?;
    let missions: Vec<(String,)> = tx
        .records()?
        .select(&Query::table(&TABLE).columns(&["mission"]))?;
    for (mission,) in missions {
        let Some(ledger) = tx.records()?.get(&TABLE, &[mission.as_str().into()])? else {
            continue;
        };
        let ledger = ledger.row;
        let first = first_start(tx, &mission)?.unwrap_or(ledger.written);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "microseconds of these years"
        )]
        let updated_micros = (seconds(ledger.updated_at) * 1_000_000.0).round() as i64;
        tx.execute(
            "INSERT INTO ai6_kept_run_ledgers \
             (mission, operation, header, updated_micros, cut, next_seq, bytes, revision) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT (mission) DO UPDATE SET operation = excluded.operation, \
             header = excluded.header, updated_micros = excluded.updated_micros, \
             cut = excluded.cut, next_seq = excluded.next_seq, bytes = excluded.bytes, \
             revision = excluded.revision",
            &[
                mission.into(),
                ledger.operation.into(),
                ledger.header.into(),
                updated_micros.into(),
                ledger.cut.into(),
                ledger.next_seq.into(),
                (ledger.written - first).into(),
                revision.into(),
            ],
        )?;
    }
    Ok(())
}

/// Where the first line `mission`'s ledger holds starts; `None` when it holds none.
fn first_start(tx: &mut Tx<'_>, mission: &str) -> io::Result<Option<i64>> {
    let first = Query::table(&LINE_TABLE)
        .columns(&["start"])
        .filter(Filter::eq("mission", mission))
        .order(Order::asc("seq"))
        .limit(1);
    let found: Vec<(i64,)> = tx.records()?.select(&first)?;
    Ok(found.first().map(|(start,)| *start))
}

/// The line `mission`'s ledger is cut at when it may hold `most` bytes of the `written`, and holds
/// more: the first turn whose lines and the later ones fit, else the newest turn, else none.
fn cut_at(tx: &mut Tx<'_>, mission: &str, written: i64, most: i64) -> io::Result<Option<i64>> {
    let turns = Filter::eq("mission", mission).and(Filter::eq("opens_turn", true));
    let records = tx.records()?;
    let first = Query::table(&LINE_TABLE)
        .columns(&["seq"])
        .filter(turns.clone().and(Filter::ge("start", written - most)))
        .order(Order::asc("start"))
        .limit(1);
    let mut found: Vec<(i64,)> = records.select(&first)?;
    if found.is_empty() {
        let newest = Query::table(&LINE_TABLE)
            .columns(&["seq"])
            .filter(turns)
            .order(Order::desc("start"))
            .limit(1);
        found = records.select(&newest)?;
    }
    Ok(found.first().map(|(seq,)| *seq))
}

impl SqlRegistry {
    /// Removes `mission`'s ledger with its copy in the tables the move kept, and answers how many
    /// ledgers and lines there were. The caller holds both tables.
    pub(super) fn remove_ledger(&self, tx: &mut Tx<'_>, mission: &str) -> io::Result<(u64, u64)> {
        if self.db.keeps(FAMILY.kept) {
            for table in [FAMILY.kept, LINES.kept] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE mission = $1"),
                    &[mission.into()],
                )?;
            }
        }
        let records = tx.records()?;
        let lines = records.delete_where(&LINE_TABLE, &Filter::eq("mission", mission))?;
        let ledger = records.delete(&TABLE, &[mission.into()])?;
        Ok((ledger.into(), lines))
    }

    /// Removes the lines of `mission`'s ledger before `seq`, and answers how many there were.
    fn cut_ledger(&self, tx: &mut Tx<'_>, mission: &str, seq: i64) -> io::Result<u64> {
        let before = Filter::eq("mission", mission).and(Filter::lt("seq", seq));
        let gone = tx.records()?.delete_where(&LINE_TABLE, &before)?;
        if gone > 0 && self.db.keeps(LINES.kept) {
            tx.execute(
                "DELETE FROM ai6_kept_run_ledger_lines WHERE mission = $1 AND seq < $2",
                &[mission.into(), seq.into()],
            )?;
        }
        Ok(gone)
    }
}

impl RunLedgerStore for SqlRegistry {
    fn append_run_ledger(&self, write: &LedgerWrite<'_>) -> io::Result<()> {
        let limits = self.current_limits();
        let limits = &limits.ledgers;
        write.validate(limits.line_bytes)?;
        let updated_at = instant(write.at)?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE, &*LINE_TABLE])?;
            let (mut cut, mut next_seq, mut written) = records
                .get(&TABLE, &[write.mission.into()])?
                .map_or((0, 0, 0), |held| {
                    (held.row.cut, held.row.next_seq, held.row.written)
                });
            for line in write.lines {
                let row = LineRow {
                    mission: write.mission.to_owned(),
                    seq: next_seq,
                    start: written,
                    opens_turn: opens_turn(line),
                    line: line.clone(),
                };
                records.insert(&LINE_TABLE, &row)?;
                next_seq += 1;
                written = written.saturating_add(length(line));
            }
            let most = row_limit(limits.ledger_bytes);
            // Past the bound only when all that was ever written is.
            if written > most
                && let Some(first) = first_start(tx, write.mission)?
                && written - first > most
                && let Some(seq) = cut_at(tx, write.mission, written, most)?
            {
                cut += kept(self.cut_ledger(tx, write.mission, seq)?);
            }
            let records = tx.records()?;
            records.put(
                &TABLE,
                &LedgerRow {
                    mission: write.mission.to_owned(),
                    operation: write.operation.to_owned(),
                    updated_at,
                    cut,
                    next_seq,
                    written,
                    header: write.header.to_owned(),
                },
            )?;
            let Some(ledgers) = limits.ledgers.get() else {
                return Ok(());
            };
            let past: Vec<(String,)> = records.select(
                &Query::table(&TABLE)
                    .order(Order::desc("updated_at").then_desc("mission"))
                    .offset(ledgers),
            )?;
            for (mission,) in past {
                self.remove_ledger(tx, &mission)?;
            }
            Ok(())
        })
    }

    fn run_ledger(&self, mission: &str) -> io::Result<Option<RunLedger>> {
        self.read(|tx| {
            let records = tx.records()?;
            let Some(ledger) = records.get(&TABLE, &[mission.into()])? else {
                return Ok(None);
            };
            let lines: Vec<(String,)> = records.select(
                &Query::table(&LINE_TABLE)
                    .columns(&["line"])
                    .filter(Filter::eq("mission", mission))
                    .order(Order::asc("seq")),
            )?;
            Ok(Some(RunLedger {
                mission: ledger.row.mission,
                operation: ledger.row.operation,
                header: ledger.row.header,
                lines: lines.into_iter().map(|(line,)| line).collect(),
                cut: count(ledger.row.cut)?,
                updated_at: seconds(ledger.row.updated_at),
            }))
        })
    }
}
