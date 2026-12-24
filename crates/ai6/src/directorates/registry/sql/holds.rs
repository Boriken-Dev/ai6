//! Holds in a table of records: one row per Agent, Operation and route.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Query, Table};
use guatiao::Timestamp;
use guatiao_serde::Serde;

use super::db::Row;
use super::moves::{Family, GiveBack};
use super::rows::{bounded, exact, seconds, unread};
use super::{SqlRegistry, to_json};
use crate::directorates::m::roster::RouteRef;
use crate::directorates::registry::holds::{HoldStore, RosterHold};
use crate::directorates::registry::limits::HoldLimits;
use crate::directorates::registry::store::{invalid_data, validate_registry_key};

/// A [`RosterHold`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct HoldRow {
    operation: String,
    agent: String,
    /// The digest of the route held ([`RosterHold::route_key`]), `-` for every route.
    route_key: String,
    route: Option<Serde<RouteRef, RouteRef>>,
    reason: String,
    by: String,
    at: Timestamp,
    approval: Option<String>,
}

pub(super) static TABLE: LazyLock<Table<HoldRow>> = LazyLock::new(|| {
    Table::new::<HoldRow>(FAMILY.records)
        .key(&["operation", "agent", "route_key"])
        .flatten("route")
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_roster_holds",
    kept: "ai6_kept_roster_holds",
    key: &["operation", "agent", "route"],
    columns: &["record"],
    records: "ai6_rec_roster_holds",
    table: || &*TABLE,
    beside: &[],
    check: |row| old_row(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_row(row)?;
        tx.records()?.insert(&TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        GiveBack {
            table: &TABLE,
            kept: (
                "ai6_kept_roster_holds",
                &["operation", "agent", "route"],
                "record",
            ),
            same: |text, row| {
                old_hold(text)
                    .and_then(|hold| HoldRow::of(&hold))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let hold = RosterHold::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_roster_holds (operation, agent, route, record, revision) \
                     VALUES ($1, $2, $3, $4, $5) ON CONFLICT (operation, agent, route) \
                     DO UPDATE SET record = excluded.record, revision = excluded.revision",
                    &[
                        row.operation.as_str().into(),
                        row.agent.as_str().into(),
                        row.route_key.as_str().into(),
                        to_json(&hold)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

fn old_hold(text: &str) -> io::Result<RosterHold> {
    serde_json::from_str(text).map_err(|error| unread("a hold", &error))
}

fn old_row(row: &Row) -> io::Result<HoldRow> {
    let hold = HoldRow::of(&old_hold(&row.text(3)?)?)?;
    if hold.operation != row.text(0)?
        || hold.agent != row.text(1)?
        || hold.route_key != row.text(2)?
    {
        return Err(invalid_data(
            "the hold is of another Operation, Agent or route than its row",
        ));
    }
    Ok(hold)
}

impl HoldRow {
    fn of(hold: &RosterHold) -> io::Result<Self> {
        Ok(Self {
            operation: hold.operation.clone(),
            agent: hold.agent.clone(),
            route_key: RosterHold::route_key(hold.route.as_ref()),
            route: hold.route.clone().map(Serde::new),
            reason: hold.reason.clone(),
            by: hold.by.clone(),
            at: exact(hold.at)?,
            approval: hold.approval.clone(),
        })
    }
}

impl From<HoldRow> for RosterHold {
    fn from(row: HoldRow) -> Self {
        Self {
            operation: row.operation,
            agent: row.agent,
            route: row.route.map(Serde::into_inner),
            reason: row.reason,
            by: row.by,
            at: seconds(row.at),
            approval: row.approval,
        }
    }
}

fn within(hold: &RosterHold, limits: &HoldLimits) -> io::Result<()> {
    if !bounded(hold, limits.record_bytes)? {
        return Err(invalid_data("the hold exceeds the size limit"));
    }
    Ok(())
}

/// The hold `row` is, checked against the size limit and its bounds.
fn checked(row: HoldRow, limits: &HoldLimits) -> io::Result<RosterHold> {
    let hold = RosterHold::from(row);
    within(&hold, limits)?;
    hold.validate(limits)
        .map_err(|error| invalid_data(error.to_string()))?;
    Ok(hold)
}

impl HoldStore for SqlRegistry {
    fn put_hold(&self, hold: &RosterHold) -> io::Result<()> {
        let limits = self.current_limits();
        hold.validate(&limits.holds)?;
        within(hold, &limits.holds)?;
        let row = HoldRow::of(hold)?;
        let key = [&row.operation, &row.agent, &row.route_key].map(|part| part.as_str().into());
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            if records.get(&TABLE, &key)?.is_none() {
                let count = records.count(&TABLE, &Filter::all())?;
                if !limits.holds.holds.allows(count + 1) {
                    return Err(invalid_data("too many holds"));
                }
            }
            records.put(&TABLE, &row)?;
            Ok(())
        })
    }

    fn holds(&self, operation: &str) -> io::Result<Vec<RosterHold>> {
        validate_registry_key(operation)?;
        let limits = self.current_limits();
        let of_operation = Query::table(&TABLE).filter(Filter::eq("operation", operation));
        let rows = self
            .read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.rows(&TABLE, &of_operation)?) })?;
        Ok(rows
            .into_iter()
            .filter_map(|stored| checked(stored.row, &limits.holds).ok())
            .collect())
    }

    fn lift_hold(
        &self,
        operation: &str,
        agent: &str,
        route: Option<&RouteRef>,
    ) -> io::Result<Option<RosterHold>> {
        validate_registry_key(operation)?;
        validate_registry_key(agent)?;
        let limits = self.current_limits();
        let key = [operation, agent, &RosterHold::route_key(route)].map(|part| part.into());
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            let Some(held) = records.get(&TABLE, &key)? else {
                return Ok(None);
            };
            let hold = checked(held.row, &limits.holds)?;
            records.delete(&TABLE, &key)?;
            Ok(Some(hold))
        })
    }
}
