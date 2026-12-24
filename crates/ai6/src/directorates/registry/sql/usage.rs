//! The usage ledgers in a table of records: a row for what a Mission consumed, one for each of its
//! Runs and one for what it spent on each day, so the day's spending of an Operation is a range of
//! an index and not a read of every ledger.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Query, Table};

use super::db::{Tx, Value};
use super::moves::Family;
use super::rows::{bounded, count, kept, unread};
use super::{SqlRegistry, to_json};
use crate::directorates::medical::usage::{CacheAsk, MissionUsage, RunCache, UsageTotals, utc_day};
use crate::directorates::registry::limits::UsageLimits;
use crate::directorates::registry::store::invalid_data;
use crate::directorates::registry::usage::{UsageStore, add_usage, without_run};

/// What a row of a ledger is of.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
#[map(rename_all = "snake_case")]
enum Part {
    /// Everything the Mission's Runs consumed; its `name` is empty.
    Mission,
    /// The Run `name`'s share.
    Run,
    /// What was spent on the UTC day `name`; its tokens are not kept.
    Day,
}

/// A row of a [`MissionUsage`] as the database keeps it. The hit rates are worked out from the
/// Runs' shares when it is read.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct UsageRow {
    /// Empty for usage outside any Operation.
    operation: String,
    mission: String,
    part: Part,
    name: String,
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
    cost_micro_usd: i64,
    /// The kind of a Run and the prompt cache lifetime asked for it, when one was.
    cache_kind: Option<String>,
    cache_lifetime: Option<String>,
}

pub(super) static TABLE: LazyLock<Table<UsageRow>> = LazyLock::new(|| {
    Table::new::<UsageRow>(FAMILY.records)
        .key(&["operation", "mission", "part", "name"])
        // Holds what the sum of a day reads, so the rows are not.
        .index(&["part", "name", "operation", "cost_micro_usd"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_usage",
    kept: "ai6_kept_usage",
    key: &["operation", "mission"],
    columns: &["ledger"],
    records: "ai6_rec_usage",
    table: || &*TABLE,
    beside: &[],
    check: |row| old_ledger(&row.text(2)?).map(|_| ()),
    take_in: |tx, row| {
        let usage = old_ledger(&row.text(2)?)?;
        let rows = rows_of(&row.text(0)?, &row.text(1)?, &usage);
        let records = tx.records()?;
        for row in rows.values() {
            records.insert(&TABLE, row)?;
        }
        Ok(rows.len() as u64)
    },
    give_back,
};

fn old_ledger(text: &str) -> io::Result<MissionUsage> {
    serde_json::from_str(text).map_err(|error| unread("a usage ledger", &error))
}

/// Writes each ledger the kept table lacks or holds otherwise. None is ever removed whole.
fn give_back(tx: &mut Tx<'_>, revision: i64) -> io::Result<()> {
    let ledgers: Vec<(String, String)> = tx.records()?.select(
        &Query::table(&TABLE)
            .columns(&["operation", "mission"])
            .filter(Filter::eq("part", "mission")),
    )?;
    for (operation, mission) in ledgers {
        let Some(usage) = usage_in(tx, &operation, &mission)? else {
            continue;
        };
        let key: [Value; 2] = [operation.as_str().into(), mission.as_str().into()];
        let kept = tx
            .query_opt(
                "SELECT ledger FROM ai6_kept_usage WHERE operation = $1 AND mission = $2",
                &key,
            )?
            .map(|row| old_ledger(&row.text(0)?))
            .transpose()?;
        let same = kept.is_some_and(|kept| {
            rows_of(&operation, &mission, &kept) == rows_of(&operation, &mission, &usage)
        });
        if !same {
            let [operation, mission] = key;
            tx.execute(
                "INSERT INTO ai6_kept_usage (operation, mission, ledger, revision) \
                 VALUES ($1, $2, $3, $4) ON CONFLICT (operation, mission) \
                 DO UPDATE SET ledger = excluded.ledger, revision = excluded.revision",
                &[operation, mission, to_json(&usage)?.into(), revision.into()],
            )?;
        }
    }
    Ok(())
}

/// The rows of `usage`, by what each is of.
fn rows_of(
    operation: &str,
    mission: &str,
    usage: &MissionUsage,
) -> BTreeMap<(Part, String), UsageRow> {
    let row = |part, name: &str, totals: &UsageTotals, cache: Option<&RunCache>| {
        let row = UsageRow {
            operation: operation.to_owned(),
            mission: mission.to_owned(),
            part,
            name: name.to_owned(),
            input: kept(totals.input),
            output: kept(totals.output),
            cache_read: kept(totals.cache_read),
            cache_write: kept(totals.cache_write),
            cost_micro_usd: kept(totals.cost_micro_usd),
            cache_kind: cache.map(|cache| cache.kind.clone()),
            cache_lifetime: cache.map(|cache| cache.lifetime.clone()),
        };
        ((part, name.to_owned()), row)
    };
    let mut rows = BTreeMap::from([row(Part::Mission, "", &usage.total, None)]);
    let runs: BTreeSet<&String> = usage.runs.keys().chain(usage.caches.keys()).collect();
    for run in runs {
        let totals = usage.runs.get(run).copied().unwrap_or_default();
        rows.extend([row(Part::Run, run, &totals, usage.caches.get(run))]);
    }
    for (day, cost) in &usage.daily_cost_micro_usd {
        let spent = UsageTotals {
            cost_micro_usd: *cost,
            ..UsageTotals::default()
        };
        rows.extend([row(Part::Day, day, &spent, None)]);
    }
    rows
}

/// The ledger `rows` make, `None` when there is no row.
fn ledger_of(rows: impl IntoIterator<Item = UsageRow>) -> io::Result<Option<MissionUsage>> {
    let mut found = None;
    for row in rows {
        let usage: &mut MissionUsage = found.get_or_insert_default();
        let totals = UsageTotals {
            input: count(row.input)?,
            output: count(row.output)?,
            cache_read: count(row.cache_read)?,
            cache_write: count(row.cache_write)?,
            cost_micro_usd: count(row.cost_micro_usd)?,
        };
        match row.part {
            Part::Mission => usage.total = totals,
            Part::Run => {
                if let (Some(kind), Some(lifetime)) = (row.cache_kind, row.cache_lifetime) {
                    let cache = RunCache {
                        kind,
                        lifetime,
                        hit_permille: None,
                    };
                    usage.caches.insert(row.name.clone(), cache);
                }
                usage.runs.insert(row.name, totals);
            }
            Part::Day => {
                usage
                    .daily_cost_micro_usd
                    .insert(row.name, totals.cost_micro_usd);
            }
        }
    }
    if let Some(usage) = &mut found {
        usage.refresh_cache_rates();
    }
    Ok(found)
}

fn usage_in(tx: &mut Tx<'_>, operation: &str, mission: &str) -> io::Result<Option<MissionUsage>> {
    let of_mission = Filter::eq("operation", operation).and(Filter::eq("mission", mission));
    let rows = tx
        .records()?
        .find(&TABLE, &of_mission, &Order::by_key(), usize::MAX)?;
    ledger_of(rows.into_iter().map(|stored| stored.row))
}

/// `usage` when it is within the size of a ledger.
fn checked(usage: Option<MissionUsage>, limits: &UsageLimits) -> io::Result<Option<MissionUsage>> {
    if let Some(usage) = &usage
        && !bounded(usage, limits.ledger_bytes)?
    {
        return Err(invalid_data("usage ledger exceeds the size limit"));
    }
    Ok(usage)
}

/// Writes what `after` says otherwise than `before`, and removes what it no longer says.
fn write_changes(
    tx: &mut Tx<'_>,
    operation: &str,
    mission: &str,
    before: Option<&MissionUsage>,
    after: &MissionUsage,
) -> io::Result<()> {
    let before = before.map_or_else(BTreeMap::new, |usage| rows_of(operation, mission, usage));
    let after = rows_of(operation, mission, after);
    let records = tx.records()?;
    for (of, row) in &after {
        if before.get(of) != Some(row) {
            records.put(&TABLE, row)?;
        }
    }
    for (part, name) in before.keys().filter(|of| !after.contains_key(*of)) {
        let part = ai6_diptel::word_of(part);
        records.delete(
            &TABLE,
            &[
                operation.into(),
                mission.into(),
                part.into(),
                name.as_str().into(),
            ],
        )?;
    }
    Ok(())
}

impl SqlRegistry {
    /// Takes the Run `run` out of its Mission's ledger, and out of the copy the move kept, and
    /// answers whether the ledger had a share for it. The caller holds the table.
    pub(super) fn remove_run_usage(
        &self,
        tx: &mut Tx<'_>,
        operation: &str,
        mission: &str,
        run: &str,
    ) -> io::Result<bool> {
        let limits = self.current_limits();
        let Some(before) = checked(usage_in(tx, operation, mission)?, &limits.usage)? else {
            return Ok(false);
        };
        let mut after = before.clone();
        if !without_run(&mut after, run) {
            return Ok(false);
        }
        write_changes(tx, operation, mission, Some(&before), &after)?;
        if self.db.keeps(FAMILY.kept) {
            let key: [Value; 2] = [operation.into(), mission.into()];
            let kept = tx.query_opt(
                "SELECT ledger FROM ai6_kept_usage WHERE operation = $1 AND mission = $2",
                &key,
            )?;
            if let Some(kept) = kept {
                let mut usage = old_ledger(&kept.text(0)?)?;
                without_run(&mut usage, run);
                let [operation, mission] = key;
                tx.execute(
                    "UPDATE ai6_kept_usage SET ledger = $3 WHERE operation = $1 AND mission = $2",
                    &[operation, mission, to_json(&usage)?.into()],
                )?;
            }
        }
        Ok(true)
    }
}

impl UsageStore for SqlRegistry {
    fn record_run_usage(
        &self,
        operation: Option<&str>,
        mission: &str,
        run: &str,
        delta: &UsageTotals,
        now: i64,
        cache: Option<&CacheAsk>,
    ) -> io::Result<MissionUsage> {
        let operation = operation.unwrap_or("");
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let before = checked(usage_in(tx, operation, mission)?, &limits.usage)?;
            let mut usage = before.clone().unwrap_or_default();
            add_usage(&mut usage, run, delta, now, &limits.usage);
            usage.note_cache(run, cache);
            write_changes(tx, operation, mission, before.as_ref(), &usage)?;
            Ok(usage)
        })
    }

    fn mission_usage(
        &self,
        operation: Option<&str>,
        mission: &str,
    ) -> io::Result<Option<MissionUsage>> {
        let usage = self.read_lone(|tx| usage_in(tx, operation.unwrap_or(""), mission))?;
        checked(usage, &self.current_limits().usage)
    }

    fn operation_cost_on_day(&self, operation: Option<&str>, now: i64) -> io::Result<u64> {
        self.operations_cost_on_day(&[operation.unwrap_or("")], now)
    }

    /// One statement, however many Operations.
    fn operations_cost_on_day(&self, operations: &[&str], now: i64) -> io::Result<u64> {
        let asked = Query::table(&TABLE)
            .columns(&["operation", "cost_micro_usd"])
            .filter(
                Filter::eq("part", "day")
                    .and(Filter::eq("name", utc_day(now)))
                    .and(Filter::in_list("operation", operations.iter().copied())),
            );
        let spent: Vec<(String, i64)> =
            self.read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.select(&asked)?) })?;
        // Added here: a sum in the database fails past 64 bits, and this one stops at the most.
        let mut total = 0_u64;
        for operation in operations {
            for (_, cost) in spent.iter().filter(|(of, _)| of == operation) {
                total = total.saturating_add(count(*cost)?);
            }
        }
        Ok(total)
    }
}
