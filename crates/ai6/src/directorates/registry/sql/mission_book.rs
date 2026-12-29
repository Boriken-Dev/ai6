//! The Mission ids in tables of records: every handle given, the counters they are numbered from,
//! and the tombstones of deleted Missions, which keep a UID from being filed again.
//!
//! A handle is given in the transaction that enters its brief, under the Registry's clock, and its
//! row is never removed: a deleted Mission's handles and entries stay, so no other gets them.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Expr, Filter, Table};

use super::db::{Row, Tx, Value};
use super::moves::{Family, forget_gone};
use crate::directorates::registry::limits::BriefLimits;
use crate::directorates::registry::mission_ids::{self, MissionBook, MissionEntry, MissionHandle};
use crate::directorates::registry::store::invalid_data;

/// A handle a Mission was given, current or former.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct IdRow {
    /// The handle in lower case: two that differ only by case are one branch elsewhere.
    folded: String,
    handle: String,
    mission_id: String,
    /// What can enter again and must name the same Mission; on the row of its current handle.
    entry: Option<String>,
}

/// The last number given under a name; it only grows.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct CounterRow {
    name: String,
    last: i64,
}

/// A deleted Mission: where it was and the handle it held, each empty when it had none.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct TombstoneRow {
    mission_id: String,
    operation: String,
    handle: String,
}

pub(super) static IDS: LazyLock<Table<IdRow>> = LazyLock::new(|| {
    Table::new::<IdRow>(FAMILY.records)
        .key(&["folded"])
        .unique("ai6_rec_mission_ids_entry", &["entry"])
});

pub(super) static COUNTERS: LazyLock<Table<CounterRow>> =
    LazyLock::new(|| Table::new::<CounterRow>(COUNTER_FAMILY.records).key(&["name"]));

pub(super) static TOMBSTONES: LazyLock<Table<TombstoneRow>> =
    LazyLock::new(|| Table::new::<TombstoneRow>(TOMBSTONE_FAMILY.records).key(&["mission_id"]));

pub(super) const FAMILY: Family = Family {
    old: "ai6_mission_ids",
    kept: "ai6_kept_mission_ids",
    key: &["folded"],
    columns: &["handle", "mission_id", "entry"],
    records: "ai6_rec_mission_ids",
    table: || &*IDS,
    beside: &[],
    check: |row| old_id(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_id(row)?;
        tx.records()?.insert(&IDS, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        forget_gone(tx, &FAMILY)?;
        // An entry that went to another handle leaves its old row first: it is unique there too.
        tx.execute(
            "UPDATE ai6_kept_mission_ids SET entry = NULL WHERE entry IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM ai6_rec_mission_ids r \
             WHERE r.folded = ai6_kept_mission_ids.folded AND r.entry = ai6_kept_mission_ids.entry)",
            &[],
        )?;
        tx.execute(
            "INSERT INTO ai6_kept_mission_ids (folded, handle, mission_id, entry, revision) \
             SELECT r.folded, r.handle, r.mission_id, r.entry, CAST($1 AS BIGINT) \
             FROM ai6_rec_mission_ids r WHERE NOT EXISTS (SELECT 1 FROM ai6_kept_mission_ids k \
             WHERE k.folded = r.folded AND k.handle = r.handle AND k.mission_id = r.mission_id \
             AND coalesce(k.entry, '') = coalesce(r.entry, '')) \
             ON CONFLICT (folded) DO UPDATE SET handle = excluded.handle, \
             mission_id = excluded.mission_id, entry = excluded.entry, revision = excluded.revision",
            &[revision.into()],
        )?;
        Ok(())
    },
};

pub(super) const COUNTER_FAMILY: Family = Family {
    old: "ai6_mission_counters",
    kept: "ai6_kept_mission_counters",
    key: &["name"],
    columns: &["last"],
    records: "ai6_rec_mission_counters",
    table: || &*COUNTERS,
    beside: &[],
    check: |row| old_counter(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_counter(row)?;
        tx.records()?.insert(&COUNTERS, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        tx.execute(
            "INSERT INTO ai6_kept_mission_counters (name, last, revision) \
             SELECT r.name, r.last, CAST($1 AS BIGINT) FROM ai6_rec_mission_counters r \
             WHERE NOT EXISTS (SELECT 1 FROM ai6_kept_mission_counters k \
             WHERE k.name = r.name AND k.last = r.last) \
             ON CONFLICT (name) DO UPDATE SET last = excluded.last, revision = excluded.revision",
            &[revision.into()],
        )?;
        Ok(())
    },
};

pub(super) const TOMBSTONE_FAMILY: Family = Family {
    old: "ai6_mission_tombstones",
    kept: "ai6_kept_mission_tombstones",
    key: &["mission_id"],
    columns: &["operation", "handle"],
    records: "ai6_rec_mission_tombstones",
    table: || &*TOMBSTONES,
    beside: &[],
    check: |_| Ok(()),
    take_in: |tx, row| {
        let row = TombstoneRow {
            mission_id: row.text(0)?,
            operation: row.text(1)?,
            handle: row.text(2)?,
        };
        tx.records()?.insert(&TOMBSTONES, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        tx.execute(
            "INSERT INTO ai6_kept_mission_tombstones (mission_id, operation, handle, revision) \
             SELECT r.mission_id, r.operation, r.handle, CAST($1 AS BIGINT) \
             FROM ai6_rec_mission_tombstones r WHERE NOT EXISTS (SELECT 1 \
             FROM ai6_kept_mission_tombstones k WHERE k.mission_id = r.mission_id)",
            &[revision.into()],
        )?;
        Ok(())
    },
};

fn old_id(row: &Row) -> io::Result<IdRow> {
    let (folded, handle) = (row.text(0)?, row.text(1)?);
    if mission_ids::folded(&handle) != folded {
        return Err(invalid_data("the handle is another than its row's"));
    }
    Ok(IdRow {
        folded,
        handle,
        mission_id: row.text(2)?,
        entry: row.opt_text(3)?,
    })
}

fn old_counter(row: &Row) -> io::Result<CounterRow> {
    let last = row.int(1)?;
    if last < 0 {
        return Err(invalid_data("the counter is below zero"));
    }
    Ok(CounterRow {
        name: row.text(0)?,
        last,
    })
}

/// The Registry's handle book, inside the caller's write transaction, which holds [`IDS`] and
/// [`COUNTERS`].
struct SqlBook<'a, 'b>(&'a mut Tx<'b>);

/// The Mission the entry `name` was given.
pub(super) fn entered_in(tx: &mut Tx<'_>, name: &str) -> io::Result<Option<MissionHandle>> {
    let found = tx.records()?.find(
        &IDS,
        &Filter::eq("entry", name),
        &coqui_db::records::Order::by_key(),
        1,
    )?;
    Ok(found
        .into_iter()
        .next()
        .map(|stored| MissionHandle::new(stored.row.mission_id, stored.row.handle)))
}

/// The row of `handle`, compared without case.
fn issued_row(tx: &mut Tx<'_>, handle: &str) -> io::Result<Option<IdRow>> {
    if !mission_ids::valid_handle(handle) {
        return Ok(None);
    }
    let key: [Value; 1] = [mission_ids::folded(handle).into()];
    Ok(tx.records()?.get(&IDS, &key)?.map(|stored| stored.row))
}

/// What `handle` was given to, compared without case.
pub(super) fn issued_in(tx: &mut Tx<'_>, handle: &str) -> io::Result<Option<MissionHandle>> {
    Ok(issued_row(tx, handle)?.map(|row| MissionHandle::new(row.mission_id, row.handle)))
}

impl MissionBook for SqlBook<'_, '_> {
    fn entered(&mut self, name: &str) -> io::Result<Option<MissionHandle>> {
        entered_in(self.0, name)
    }

    fn holder(&mut self, handle: &str) -> io::Result<Option<String>> {
        Ok(issued_row(self.0, handle)?.map(|row| row.mission_id))
    }

    fn entry_of(&mut self, handle: &str) -> io::Result<Option<String>> {
        Ok(issued_row(self.0, handle)?.and_then(|row| row.entry))
    }

    fn next_number(&mut self, name: &str) -> io::Result<u64> {
        let first = CounterRow {
            name: name.to_owned(),
            last: 1,
        };
        let last = self.0.records()?.increment(&COUNTERS, &first, "last", 1)?;
        u64::try_from(last).map_err(|_| invalid_data("invalid Mission counter"))
    }

    fn issue(&mut self, mission: &MissionHandle, name: Option<&str>) -> io::Result<()> {
        let folded = mission_ids::folded(&mission.handle);
        if let Some(name) = name {
            self.0.records()?.update_where(
                &IDS,
                &Filter::eq("entry", name).and(Filter::ne("folded", folded.as_str())),
                &[("entry", Expr::null())],
            )?;
        }
        // A handle stays the Mission's that was given it first.
        let mission_id = self
            .0
            .records()?
            .get(&IDS, &[folded.as_str().into()])?
            .map_or_else(
                || mission.mission_id.clone(),
                |stored| stored.row.mission_id,
            );
        let row = IdRow {
            folded,
            handle: mission.handle.clone(),
            mission_id,
            entry: name.map(str::to_owned),
        };
        self.0.records()?.put(&IDS, &row)?;
        Ok(())
    }
}

/// The Mission `entry` names, given one when it has none.
pub(super) fn allot_in(
    tx: &mut Tx<'_>,
    entry: &MissionEntry,
    limits: &BriefLimits,
) -> io::Result<MissionHandle> {
    mission_ids::allot(&mut SqlBook(tx), entry, limits)
}

/// Gives `entry` a new Mission in place of the one it names.
pub(super) fn give_in(
    tx: &mut Tx<'_>,
    entry: &MissionEntry,
    limits: &BriefLimits,
) -> io::Result<MissionHandle> {
    mission_ids::give(&mut SqlBook(tx), entry, limits)
}

/// The Mission `entry` names, when it was deleted.
pub(super) fn deleted_entry(
    tx: &mut Tx<'_>,
    entry: &MissionEntry,
) -> io::Result<Option<MissionHandle>> {
    let Some(name) = entry.book_name() else {
        return Ok(None);
    };
    match entered_in(tx, &name)? {
        Some(mission) if tombstoned(tx, &mission.mission_id)? => Ok(Some(mission)),
        _ => Ok(None),
    }
}

/// Gives the Mission `current` names the handle `handle`.
pub(super) fn rename_in(
    tx: &mut Tx<'_>,
    current: &MissionHandle,
    handle: &str,
    limits: &BriefLimits,
) -> io::Result<MissionHandle> {
    mission_ids::rename(&mut SqlBook(tx), current, handle, limits)
}

/// Says that the Mission `mission_id` was deleted, and answers how many tombstones that made: none
/// when it had one.
pub(super) fn bury(
    tx: &mut Tx<'_>,
    mission_id: &str,
    operation: Option<&str>,
    handle: Option<&str>,
) -> io::Result<u64> {
    if tombstoned(tx, mission_id)? {
        return Ok(0);
    }
    let row = TombstoneRow {
        mission_id: mission_id.to_owned(),
        operation: operation.unwrap_or_default().to_owned(),
        handle: handle.unwrap_or_default().to_owned(),
    };
    tx.records()?.insert(&TOMBSTONES, &row)?;
    Ok(1)
}

/// What the tombstone of the Mission `key` says; `None` when there is none.
pub(super) fn retirement(tx: &mut Tx<'_>, key: &str) -> io::Result<Option<String>> {
    let found = tx.records()?.get(&TOMBSTONES, &[key.into()])?;
    Ok(found.map(|stored| {
        super::super::store::retirement(key, Some(stored.row.operation), Some(stored.row.handle))
    }))
}

/// Whether the Mission `key` was deleted.
pub(super) fn tombstoned(tx: &mut Tx<'_>, key: &str) -> io::Result<bool> {
    Ok(tx.records()?.get(&TOMBSTONES, &[key.into()])?.is_some())
}
