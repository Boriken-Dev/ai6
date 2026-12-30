//! Clearance grants in a table of records, and Agent records in SQL: one row per codename holding
//! its record as JSON.
//!
//! A grant is a permission until one of its times, so they are kept to the nanosecond.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Query, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx};
use super::moves::{Family, GiveBack};
use super::rows::{bounded, end, exact, seconds, unread};
use super::{SqlRegistry, to_json};
use crate::directorates::registry::agent_records::{
    AgentOutcomeReport, AgentRecord, AgentRecordStore, parse_record, record_bytes,
};
use crate::directorates::registry::clearance::{ClearanceGrant, ClearanceStore, GrantReads};
use crate::directorates::registry::limits::{AgentLimits, ClearanceLimits};
use crate::directorates::registry::newer::{self, Kind};
use crate::directorates::registry::store::{invalid_data, validate_registry_key};

/// A [`ClearanceGrant`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct GrantRow {
    operation: String,
    agent: String,
    clearance: String,
    signer: String,
    at: Timestamp,
    expires_at: Option<Timestamp>,
    /// The green ink that raised it; a lower has none.
    approval: Option<String>,
    model: Option<String>,
    base: Option<String>,
    reason: Option<String>,
}

pub(super) static TABLE: LazyLock<Table<GrantRow>> = LazyLock::new(|| {
    Table::new::<GrantRow>(FAMILY.records)
        .key(&["operation", "agent"])
        .index(&["agent"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_clearance_grants",
    kept: "ai6_kept_clearance_grants",
    key: &["operation", "agent"],
    columns: &["record"],
    records: "ai6_rec_clearance_grants",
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
                "ai6_kept_clearance_grants",
                &["operation", "agent"],
                "record",
            ),
            same: |text, row| {
                old_grant(text)
                    .and_then(|grant| GrantRow::of(&grant))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let grant = ClearanceGrant::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_clearance_grants (operation, agent, record, revision) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT (operation, agent) \
                     DO UPDATE SET record = excluded.record, revision = excluded.revision",
                    &[
                        grant.operation.as_str().into(),
                        grant.agent.as_str().into(),
                        to_json(&grant)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

fn old_grant(text: &str) -> io::Result<ClearanceGrant> {
    serde_json::from_str(text).map_err(|error| unread("a clearance grant", &error))
}

fn old_row(row: &Row) -> io::Result<GrantRow> {
    let grant = old_grant(&row.text(2)?)?;
    if grant.operation != row.text(0)? || grant.agent != row.text(1)? {
        return Err(invalid_data(
            "the grant is of another Operation or Agent than its row",
        ));
    }
    GrantRow::of(&grant)
}

impl GrantRow {
    fn of(grant: &ClearanceGrant) -> io::Result<Self> {
        Ok(Self {
            operation: grant.operation.clone(),
            agent: grant.agent.clone(),
            clearance: grant.clearance.clone(),
            signer: grant.signer.clone(),
            at: exact(grant.at)?,
            expires_at: grant.expires_at.map(end).transpose()?,
            approval: grant.approval.clone(),
            model: grant.model.clone(),
            base: grant.base.clone(),
            reason: grant.reason.clone(),
        })
    }
}

impl From<GrantRow> for ClearanceGrant {
    fn from(row: GrantRow) -> Self {
        Self {
            agent: row.agent,
            operation: row.operation,
            clearance: row.clearance,
            signer: row.signer,
            at: seconds(row.at),
            expires_at: row.expires_at.map(seconds),
            approval: row.approval,
            model: row.model,
            base: row.base,
            reason: row.reason,
        }
    }
}

/// The grant `row` is, checked against the size limit and its bounds.
fn checked(row: GrantRow, limits: &ClearanceLimits) -> io::Result<ClearanceGrant> {
    let grant = ClearanceGrant::from(row);
    within(&grant, limits)?;
    grant
        .validate(limits)
        .map_err(|error| invalid_data(error.to_string()))?;
    Ok(grant)
}

fn within(grant: &ClearanceGrant, limits: &ClearanceLimits) -> io::Result<()> {
    if !bounded(grant, limits.record_bytes)? {
        return Err(invalid_data("the clearance grant exceeds the size limit"));
    }
    Ok(())
}

/// The Agent's grant in `operation`, read within a transaction.
fn grant_in(
    tx: &mut Tx<'_>,
    operation: &str,
    agent: &str,
    limits: &ClearanceLimits,
) -> io::Result<Option<ClearanceGrant>> {
    tx.records()?
        .get(&TABLE, &[operation.into(), agent.into()])?
        .map(|stored| checked(stored.row, limits))
        .transpose()
}

/// Removes `agent`'s raises in `operation` (every Operation when `None`) within a write
/// transaction that holds the table; lowers stay. Returns how many were removed.
pub(super) fn remove_raises_in(
    tx: &mut Tx<'_>,
    agent: &str,
    operation: Option<&str>,
) -> io::Result<usize> {
    let mut raises = Filter::eq("agent", agent).and(Filter::not_null("approval"));
    if let Some(operation) = operation {
        raises = raises.and(Filter::eq("operation", operation));
    }
    let removed = tx.records()?.delete_where(&TABLE, &raises)?;
    Ok(usize::try_from(removed).unwrap_or(usize::MAX))
}

/// Puts `grant` in place of `current`, the one the Agent has there; one more is refused past the
/// bound.
fn put(
    tx: &mut Tx<'_>,
    grant: &GrantRow,
    current: bool,
    limits: &ClearanceLimits,
) -> io::Result<()> {
    let records = tx.records()?;
    if !current
        && !limits
            .grants
            .allows(records.count(&TABLE, &Filter::all())? + 1)
    {
        return Err(invalid_data("too many clearance grants"));
    }
    records.put(&TABLE, grant)?;
    Ok(())
}

impl ClearanceStore for SqlRegistry {
    fn put_clearance_grant(&self, grant: &ClearanceGrant) -> io::Result<()> {
        let limits = self.current_limits();
        grant.validate(&limits.clearance)?;
        within(grant, &limits.clearance)?;
        let row = GrantRow::of(grant)?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            let key = [row.operation.as_str().into(), row.agent.as_str().into()];
            let current = records.get(&TABLE, &key)?.is_some();
            put(tx, &row, current, &limits.clearance)
        })
    }

    fn replace_clearance_grant(
        &self,
        expected: Option<&ClearanceGrant>,
        grant: &ClearanceGrant,
    ) -> io::Result<bool> {
        let limits = self.current_limits();
        grant.validate(&limits.clearance)?;
        within(grant, &limits.clearance)?;
        let row = GrantRow::of(grant)?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let current = grant_in(tx, &grant.operation, &grant.agent, &limits.clearance)?;
            if current.as_ref() != expected {
                return Ok(false);
            }
            put(tx, &row, current.is_some(), &limits.clearance)?;
            Ok(true)
        })
    }

    fn clearance_grant(&self, operation: &str, agent: &str) -> io::Result<Option<ClearanceGrant>> {
        validate_registry_key(operation)?;
        validate_registry_key(agent)?;
        let limits = self.current_limits();
        self.read_lone(|tx| grant_in(tx, operation, agent, &limits.clearance))
    }

    fn clearance_grants(&self, operation: &str) -> io::Result<Vec<ClearanceGrant>> {
        validate_registry_key(operation)?;
        let limits = self.current_limits();
        let of_operation = Query::table(&TABLE).filter(Filter::eq("operation", operation));
        let rows = self
            .read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.rows(&TABLE, &of_operation)?) })?;
        Ok(rows
            .into_iter()
            .filter_map(|stored| checked(stored.row, &limits.clearance).ok())
            .collect())
    }

    fn clearance_grant_reads(&self) -> io::Result<GrantReads> {
        let limits = self.current_limits();
        let rows = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx.records()?.rows(&TABLE, &Query::table(&TABLE))?)
        })?;
        Ok(rows
            .into_iter()
            .map(|stored| {
                let key = (stored.row.operation.clone(), stored.row.agent.clone());
                (key, checked(stored.row, &limits.clearance))
            })
            .collect())
    }

    fn remove_clearance_grant_if(&self, expected: &ClearanceGrant) -> io::Result<bool> {
        let (operation, agent) = (expected.operation.as_str(), expected.agent.as_str());
        validate_registry_key(operation)?;
        validate_registry_key(agent)?;
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            if grant_in(tx, operation, agent, &limits.clearance)?.as_ref() != Some(expected) {
                return Ok(false);
            }
            Ok(tx
                .records()?
                .delete(&TABLE, &[operation.into(), agent.into()])?)
        })
    }

    fn remove_clearance_grant(
        &self,
        operation: &str,
        agent: &str,
    ) -> io::Result<Option<ClearanceGrant>> {
        validate_registry_key(operation)?;
        validate_registry_key(agent)?;
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let grant = grant_in(tx, operation, agent, &limits.clearance)?;
            if grant.is_some() {
                tx.records()?
                    .delete(&TABLE, &[operation.into(), agent.into()])?;
            }
            Ok(grant)
        })
    }
}

/// Counts `report` into its Agent's record within a write transaction at `revision`.
pub(super) fn count_in(
    tx: &mut Tx<'_>,
    revision: i64,
    report: &AgentOutcomeReport,
    limits: &AgentLimits,
) -> io::Result<AgentRecord> {
    let stored = tx
        .query_opt(
            "SELECT record FROM ai6_agent_records WHERE agent = $1",
            &[report.agent.as_str().into()],
        )?
        .map(|row| row.text(0))
        .transpose()?;
    let mut record = match &stored {
        Some(text) => parse_record(&report.agent, text.as_bytes(), limits)?,
        None => AgentRecord::new(report.agent.clone()),
    };
    if record.count(report, limits)? {
        let text = String::from_utf8(record_bytes(&record, limits)?).map_err(io::Error::other)?;
        let text = newer::over_row(
            Kind::AgentRecord,
            &report.agent,
            stored,
            text,
            limits.record_bytes,
        );
        tx.execute(
            "INSERT INTO ai6_agent_records (agent, record, revision) VALUES ($1, $2, $3) \
             ON CONFLICT (agent) DO UPDATE SET record = excluded.record, \
             revision = excluded.revision",
            &[report.agent.as_str().into(), text.into(), revision.into()],
        )?;
    }
    Ok(record)
}

impl AgentRecordStore for SqlRegistry {
    fn record_agent_outcome(&self, report: &AgentOutcomeReport) -> io::Result<AgentRecord> {
        self.write(|tx, revision| count_in(tx, revision, report, &self.current_limits().agents))
    }

    fn agent_record(&self, agent: &str) -> io::Result<Option<AgentRecord>> {
        self.read_lone(|tx| {
            tx.query_opt(
                "SELECT record FROM ai6_agent_records WHERE agent = $1",
                &[agent.into()],
            )?
            .map(|row| {
                parse_record(
                    agent,
                    row.text(0)?.as_bytes(),
                    &self.current_limits().agents,
                )
            })
            .transpose()
        })
    }

    fn agent_records(&self) -> io::Result<Vec<AgentRecord>> {
        let rows =
            self.read_lone(|tx| tx.query("SELECT record, agent FROM ai6_agent_records", &[]))?;
        let mut records = Vec::with_capacity(rows.len());
        for row in rows {
            let agent = row.text(1)?;
            let read = parse_record(
                &agent,
                row.text(0)?.as_bytes(),
                &self.current_limits().agents,
            );
            records.extend(newer::listed_as(Kind::AgentRecord, &agent, read));
        }
        records.sort_by(|left, right| left.agent.cmp(&right.agent));
        Ok(records)
    }
}
