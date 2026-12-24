//! Quarantines and the incidents that lead to them, in tables of records. Whether an Agent may run
//! is a look at its own rows.
//!
//! Times are kept to the nanosecond: an incident counts or not by the time of a lift.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Query, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx};
use super::moves::{Family, GiveBack, forget_gone};
use super::rows::{bounded, exact, seconds, unread};
use super::{SqlRegistry, agents, to_json};
use crate::directorates::medical::quarantine::{Incident, IncidentKind};
use crate::directorates::registry::limits::QuarantineLimits;
use crate::directorates::registry::quarantine::{
    Quarantine, QuarantineStore, add_incident, quarantine_report, validate_quarantine,
};
use crate::directorates::registry::store::invalid_data;

/// A [`Quarantine`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct QuarantineRow {
    agent: String,
    /// The Operation it is in; empty for every Operation.
    scope: String,
    reason: String,
    by: String,
    at: Timestamp,
}

/// An [`Incident`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct IncidentRow {
    agent: String,
    /// Orders an Agent's incidents as they were recorded.
    seq: i64,
    kind: IncidentKind,
    at: Timestamp,
    operation: Option<String>,
    mission: String,
}

pub(super) static TABLE: LazyLock<Table<QuarantineRow>> =
    LazyLock::new(|| Table::new::<QuarantineRow>(FAMILY.records).key(&["agent", "scope"]));

pub(super) static INCIDENT_TABLE: LazyLock<Table<IncidentRow>> =
    LazyLock::new(|| Table::new::<IncidentRow>(INCIDENTS.records).key(&["agent", "seq"]));

pub(super) const FAMILY: Family = Family {
    old: "ai6_quarantines",
    kept: "ai6_kept_quarantines",
    key: &["agent", "scope"],
    columns: &["record"],
    records: "ai6_rec_quarantines",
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
            kept: ("ai6_kept_quarantines", &["agent", "scope"], "record"),
            same: |text, row| {
                old_quarantine(text)
                    .and_then(|record| QuarantineRow::of(&record))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let record = Quarantine::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_quarantines (agent, scope, record, revision) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT (agent, scope) \
                     DO UPDATE SET record = excluded.record, revision = excluded.revision",
                    &[
                        row.agent.as_str().into(),
                        row.scope.as_str().into(),
                        to_json(&record)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

pub(super) const INCIDENTS: Family = Family {
    old: "ai6_incidents",
    kept: "ai6_kept_incidents",
    key: &["agent"],
    columns: &["history"],
    records: "ai6_rec_incidents",
    table: || &*INCIDENT_TABLE,
    beside: &[],
    check: |row| {
        old_history(&row.text(1)?)
            .and_then(|history| rows_of("", &history))
            .map(|_| ())
    },
    take_in: |tx, row| {
        let rows = rows_of(&row.text(0)?, &old_history(&row.text(1)?)?)?;
        let records = tx.records()?;
        for row in &rows {
            records.insert(&INCIDENT_TABLE, row)?;
        }
        Ok(rows.len() as u64)
    },
    give_back: |tx, revision| {
        forget_gone(tx, &INCIDENTS)?;
        let agents: Vec<(String,)> = tx
            .records()?
            .select(&Query::table(&INCIDENT_TABLE).columns(&["agent"]).distinct())?;
        for (agent,) in agents {
            let history: Vec<Incident> = incidents_in(tx, &agent)?
                .into_iter()
                .map(Incident::from)
                .collect();
            tx.execute(
                "INSERT INTO ai6_kept_incidents (agent, history, revision) VALUES ($1, $2, $3) \
                 ON CONFLICT (agent) DO UPDATE SET history = excluded.history, \
                 revision = excluded.revision",
                &[agent.into(), to_json(&history)?.into(), revision.into()],
            )?;
        }
        Ok(())
    },
};

fn old_quarantine(text: &str) -> io::Result<Quarantine> {
    serde_json::from_str(text).map_err(|error| unread("a quarantine", &error))
}

fn old_row(row: &Row) -> io::Result<QuarantineRow> {
    let record = QuarantineRow::of(&old_quarantine(&row.text(2)?)?)?;
    if record.agent != row.text(0)? || record.scope != row.text(1)? {
        return Err(invalid_data(
            "the quarantine is of another Agent or Operation than its row",
        ));
    }
    Ok(record)
}

fn old_history(text: &str) -> io::Result<Vec<Incident>> {
    serde_json::from_str(text).map_err(|error| unread("a history of incidents", &error))
}

/// The rows of `history`, all of an Agent's.
fn rows_of(agent: &str, history: &[Incident]) -> io::Result<Vec<IncidentRow>> {
    (0..)
        .zip(history)
        .map(|(seq, incident)| IncidentRow::of(agent, seq, incident))
        .collect()
}

impl QuarantineRow {
    fn of(record: &Quarantine) -> io::Result<Self> {
        Ok(Self {
            agent: record.agent.clone(),
            scope: scope(record.operation.as_deref()).to_owned(),
            reason: record.reason.clone(),
            by: record.by.clone(),
            at: exact(record.at)?,
        })
    }
}

impl From<QuarantineRow> for Quarantine {
    fn from(row: QuarantineRow) -> Self {
        Self {
            agent: row.agent,
            operation: (!row.scope.is_empty()).then_some(row.scope),
            reason: row.reason,
            by: row.by,
            at: seconds(row.at),
        }
    }
}

impl IncidentRow {
    fn of(agent: &str, seq: i64, incident: &Incident) -> io::Result<Self> {
        Ok(Self {
            agent: agent.to_owned(),
            seq,
            kind: incident.kind,
            at: exact(incident.at)?,
            operation: incident.operation.clone(),
            mission: incident.mission.clone(),
        })
    }
}

impl From<IncidentRow> for Incident {
    fn from(row: IncidentRow) -> Self {
        Self {
            kind: row.kind,
            at: seconds(row.at),
            operation: row.operation,
            mission: row.mission,
        }
    }
}

/// The scope a quarantine is kept under: its Operation, or '' for every Operation.
fn scope(operation: Option<&str>) -> &str {
    operation.unwrap_or("")
}

/// The quarantine `row` is, refused past the bound in force.
fn within(row: QuarantineRow, limits: &QuarantineLimits) -> io::Result<Quarantine> {
    let record = Quarantine::from(row);
    if !bounded(&record, limits.record_bytes)? {
        return Err(invalid_data("quarantine record exceeds the size limit"));
    }
    Ok(record)
}

/// The incidents of `agent`, in the order they were recorded.
fn incidents_in(tx: &mut Tx<'_>, agent: &str) -> io::Result<Vec<IncidentRow>> {
    let rows = tx.records()?.find(
        &INCIDENT_TABLE,
        &Filter::eq("agent", agent),
        &Order::by_key(),
        usize::MAX,
    )?;
    Ok(rows.into_iter().map(|stored| stored.row).collect())
}

impl QuarantineStore for SqlRegistry {
    fn quarantine_agent(&self, record: &Quarantine) -> io::Result<Quarantine> {
        validate_quarantine(record)?;
        let limits = self.current_limits();
        let row = QuarantineRow::of(record)?;
        // The Agent's own record, counted below, is text beside the clock.
        self.write(|tx, revision| {
            let records = tx.records()?;
            records.hold(&[&*TABLE, &*agents::TABLE])?;
            let key = [row.agent.as_str().into(), row.scope.as_str().into()];
            if let Some(held) = records.get(&TABLE, &key)? {
                return within(held.row, &limits.quarantine);
            }
            let count = records.count(&TABLE, &Filter::all())?;
            if !limits.quarantine.records.allows(count + 1) {
                return Err(io::Error::other("too many quarantine records"));
            }
            records.insert(&TABLE, &row)?;
            // In the same transaction, so no Station reads the raise once the quarantine is
            // stored.
            agents::remove_raises_in(tx, &record.agent, record.operation.as_deref())?;
            // A full or unreadable Agent record never keeps a quarantine from being stored.
            let _ = agents::count_in(tx, revision, &quarantine_report(record), &limits.agents);
            Ok(record.clone())
        })
    }

    fn release_quarantine(&self, agent: &str, operation: Option<&str>) -> io::Result<bool> {
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            Ok(records.delete(&TABLE, &[agent.into(), scope(operation).into()])?)
        })
    }

    fn quarantines(&self) -> io::Result<Vec<Quarantine>> {
        let limits = self.current_limits();
        self.read_lone(|tx| -> io::Result<_> {
            Ok(tx.records()?.rows(&TABLE, &Query::table(&TABLE))?)
        })?
        .into_iter()
        .map(|stored| within(stored.row, &limits.quarantine))
        .collect()
    }

    fn is_quarantined(&self, agent: &str, operation: Option<&str>) -> io::Result<bool> {
        let covering = Filter::in_list("scope", [scope(None), scope(operation)]);
        let asked = Query::table(&TABLE).filter(Filter::eq("agent", agent).and(covering));
        self.read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.exists(&asked)?) })
    }

    fn record_incident(&self, agent: &str, incident: Incident) -> io::Result<Vec<Incident>> {
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*INCIDENT_TABLE])?;
            let before = incidents_in(tx, agent)?;
            let mut history: Vec<Incident> = before.iter().cloned().map(Incident::from).collect();
            add_incident(&mut history, incident, &limits.quarantine);
            // What is left of the history is in its order, with the new one last.
            let (added, left) = match history.split_last() {
                Some((added, left)) => (Some(added), left),
                None => (None, &[][..]),
            };
            let mut left = left.iter().peekable();
            let records = tx.records()?;
            let mut gone = false;
            for row in &before {
                let held = Incident::from(row.clone());
                if left.next_if(|incident| **incident == held).is_none() {
                    records.delete(&INCIDENT_TABLE, &[agent.into(), row.seq.into()])?;
                    gone = true;
                }
            }
            if let Some(added) = added {
                let seq = before.last().map_or(0, |row| row.seq + 1);
                records.insert(&INCIDENT_TABLE, &IncidentRow::of(agent, seq, added)?)?;
            }
            if gone && self.db.keeps(INCIDENTS.kept) {
                // The way back writes it again, of what is left.
                tx.execute(
                    "DELETE FROM ai6_kept_incidents WHERE agent = $1",
                    &[agent.into()],
                )?;
            }
            Ok(history)
        })
    }

    fn incidents(&self, agent: &str) -> io::Result<Vec<Incident>> {
        let rows = self.read_lone(|tx| incidents_in(tx, agent))?;
        Ok(rows.into_iter().map(Incident::from).collect())
    }
}
