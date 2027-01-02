//! Charge records and their fenced leases in a table of records, one row per scope.
//!
//! Times are kept to the nanosecond: a control names the turn it started by the time that turn
//! began, which is compared with the turns and the turn under way. A write decides on the charge
//! alone, so it holds the table and takes no clock. Leases lapse on the database's clock: a claim
//! reads it once the table is held, a change of a charge before, since it writes only the record
//! it read.

use std::io;
use std::sync::LazyLock;
use std::time::Duration;

use coqui_db::ErrorKind;
use coqui_db::records::{Filter, Order, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx};
use super::moves::{Family, GiveBack};
use super::rows::{bounded, end, exact, seconds, unread};
use super::runs::{RanOnRow, listed};
use super::{SqlRegistry, to_json};
use crate::directorates::medical::usage::UsageTotals;
use crate::directorates::registry::charges::{
    ChargeApproval, ChargeControl, ChargeDay, ChargeError, ChargeFailing, ChargeLimits,
    ChargeLogEntry, ChargeRecord, ChargeStore, ChargeTriage, ChargeUpdate, ChargeWake,
    NoticesUnchanged, acknowledge, add_control, add_message, apply, claim, restart_now,
    validate_scope, wake_now,
};
use crate::directorates::registry::control_note::{ControlNote, ResourceNote};
use crate::directorates::registry::store::invalid_data;

/// How often a change of a charge is tried without holding the charges while it is worked out.
const UNHELD_TRIES: usize = 3;

/// A [`ChargeRecord`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ChargeRow {
    scope: String,
    agent: String,
    station: String,
    fence: u64,
    lease_expires: Timestamp,
    opened_at: Timestamp,
    provider_id: Option<String>,
    handler: Option<String>,
    last_wake: Option<Timestamp>,
    next_wake: Option<Timestamp>,
    context_tokens: Option<u64>,
    turns: Vec<Timestamp>,
    #[map(with = listed)]
    logbook: Vec<ChargeLogEntry>,
    seen: Vec<String>,
    #[map(with = listed)]
    controls: Vec<ChargeControl>,
    #[map(with = listed)]
    taken: Vec<ChargeControl>,
    failed_turns: u32,
    failing: Option<FailingRow>,
    running_since: Option<Timestamp>,
    triage: TriageRow,
    #[map(with = listed)]
    approvals: Vec<ChargeApproval>,
    ran_on: Option<RanOnRow>,
    notices_unchanged: Option<NoticesRow>,
    #[map(default)]
    spent: Vec<SpentRow>,
}

/// A [`ChargeFailing`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct FailingRow {
    reason: String,
    retry_after: Timestamp,
    tools_unanswered: bool,
}

/// A [`ChargeTriage`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct TriageRow {
    agent: Option<String>,
    provider_id: Option<String>,
    handler: Option<String>,
    context_tokens: Option<u64>,
    turns: Vec<Timestamp>,
}

/// A [`NoticesUnchanged`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct NoticesRow {
    digest: String,
    turns: u32,
}

/// A [`ChargeDay`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct SpentRow {
    day: String,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    cost_micro_usd: u64,
}

pub(super) static TABLE: LazyLock<Table<ChargeRow>> = LazyLock::new(|| {
    Table::new::<ChargeRow>(FAMILY.records)
        .key(&["scope"])
        .flatten("failing")
        .flatten("triage")
        .flatten("ran_on")
        .flatten("notices_unchanged")
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_charges",
    kept: "ai6_kept_charges",
    key: &["scope"],
    columns: &["record"],
    records: "ai6_rec_charges",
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
            kept: ("ai6_kept_charges", &["scope"], "record"),
            same: |text, row| {
                old_charge(text)
                    .and_then(|record| ChargeRow::of(&record))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let record = ChargeRecord::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_charges (scope, record, revision) VALUES ($1, $2, $3) \
                     ON CONFLICT (scope) DO UPDATE SET record = excluded.record, \
                     revision = excluded.revision",
                    &[
                        record.scope.as_str().into(),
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

fn old_charge(text: &str) -> io::Result<ChargeRecord> {
    serde_json::from_str(text).map_err(|error| unread("a charge", &error))
}

fn old_row(row: &Row) -> io::Result<ChargeRow> {
    let record = old_charge(&row.text(1)?)?;
    if record.scope != row.text(0)? {
        return Err(invalid_data("the charge has another scope than its row"));
    }
    ChargeRow::of(&record)
}

fn all_of(turns: &[f64]) -> io::Result<Vec<Timestamp>> {
    turns.iter().copied().map(exact).collect()
}

impl ChargeRow {
    fn of(record: &ChargeRecord) -> io::Result<Self> {
        let at = |at: Option<f64>| at.map(exact).transpose();
        let turns = all_of(&record.turns)?;
        let triage_turns = all_of(&record.triage.turns)?;
        let record = record.clone();
        Ok(Self {
            scope: record.scope,
            agent: record.agent,
            station: record.station,
            fence: record.fence,
            lease_expires: end(record.lease_expires)?,
            opened_at: exact(record.opened_at)?,
            provider_id: record.provider_id,
            handler: record.handler,
            last_wake: at(record.last_wake)?,
            next_wake: record.next_wake.map(end).transpose()?,
            context_tokens: record.context_tokens,
            turns,
            logbook: record.logbook,
            seen: record.seen,
            controls: record.controls,
            taken: record.taken,
            failed_turns: record.failed_turns,
            failing: record
                .failing
                .map(|failing| {
                    Ok::<_, io::Error>(FailingRow {
                        reason: failing.reason,
                        retry_after: end(failing.retry_after)?,
                        tools_unanswered: failing.tools_unanswered,
                    })
                })
                .transpose()?,
            running_since: at(record.running_since)?,
            triage: TriageRow {
                agent: record.triage.agent,
                provider_id: record.triage.provider_id,
                handler: record.triage.handler,
                context_tokens: record.triage.context_tokens,
                turns: triage_turns,
            },
            approvals: record.approvals,
            ran_on: record.ran_on.map(RanOnRow::from),
            notices_unchanged: record.notices_unchanged.map(|notices| NoticesRow {
                digest: notices.digest,
                turns: notices.turns,
            }),
            spent: record
                .spent
                .into_iter()
                .map(|ChargeDay { day, spent }| SpentRow {
                    day,
                    input: spent.input,
                    output: spent.output,
                    cache_read: spent.cache_read,
                    cache_write: spent.cache_write,
                    cost_micro_usd: spent.cost_micro_usd,
                })
                .collect(),
        })
    }
}

impl From<ChargeRow> for ChargeRecord {
    fn from(row: ChargeRow) -> Self {
        let turns = |turns: Vec<Timestamp>| turns.into_iter().map(seconds).collect();
        Self {
            scope: row.scope,
            agent: row.agent,
            station: row.station,
            fence: row.fence,
            lease_expires: seconds(row.lease_expires),
            opened_at: seconds(row.opened_at),
            provider_id: row.provider_id,
            handler: row.handler,
            last_wake: row.last_wake.map(seconds),
            next_wake: row.next_wake.map(seconds),
            context_tokens: row.context_tokens,
            turns: turns(row.turns),
            logbook: row.logbook,
            seen: row.seen,
            controls: row.controls,
            taken: row.taken,
            failed_turns: row.failed_turns,
            failing: row.failing.map(|failing| ChargeFailing {
                reason: failing.reason,
                retry_after: seconds(failing.retry_after),
                tools_unanswered: failing.tools_unanswered,
            }),
            running_since: row.running_since.map(seconds),
            triage: ChargeTriage {
                agent: row.triage.agent,
                provider_id: row.triage.provider_id,
                handler: row.triage.handler,
                context_tokens: row.triage.context_tokens,
                turns: turns(row.triage.turns),
            },
            approvals: row.approvals,
            ran_on: row.ran_on.map(Into::into),
            notices_unchanged: row
                .notices_unchanged
                .map(|notices| NoticesUnchanged::new(notices.digest, notices.turns)),
            spent: row
                .spent
                .into_iter()
                .map(|row| {
                    let spent = UsageTotals {
                        input: row.input,
                        output: row.output,
                        cache_read: row.cache_read,
                        cache_write: row.cache_write,
                        cost_micro_usd: row.cost_micro_usd,
                    };
                    ChargeDay::new(row.day, spent)
                })
                .collect(),
        }
    }
}

fn charge_in(tx: &mut Tx<'_>, scope: &str) -> io::Result<Option<ChargeRecord>> {
    let found = tx.records()?.get(&TABLE, &[scope.into()])?;
    Ok(found.map(|stored| stored.row.into()))
}

/// The row `record` is kept as.
fn charge_row(record: &ChargeRecord, limits: &ChargeLimits) -> io::Result<ChargeRow> {
    validate_scope(&record.scope)?;
    if !bounded(record, limits.record_bytes)? {
        return Err(invalid_data("charge record exceeds the size limit"));
    }
    ChargeRow::of(record)
}

/// Keeps `record` and answers it as it was kept.
fn put_charge(
    tx: &mut Tx<'_>,
    record: &ChargeRecord,
    limits: &ChargeLimits,
) -> io::Result<ChargeRecord> {
    let row = charge_row(record, limits)?;
    tx.records()?.put(&TABLE, &row)?;
    Ok(row.into())
}

impl SqlRegistry {
    /// Runs `work` on the charges, held, at the database's clock.
    fn write_charges<T>(
        &self,
        work: impl FnOnce(&mut Tx<'_>, f64) -> Result<T, ChargeError>,
    ) -> Result<T, ChargeError> {
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE]).map_err(io::Error::from)?;
            let now = tx.now()?;
            work(tx, now)
        })
    }

    /// Changes the record of `scope` on the database's clock.
    ///
    /// The record is read and changed before the charges are held, and written only if nobody
    /// wrote it meanwhile, so a Station far from the database holds the other writers up for the
    /// write alone. A record that keeps changing is changed while held, after
    /// [`UNHELD_TRIES`]; `change` runs once a try.
    pub(super) fn change_charge<T>(
        &self,
        scope: &str,
        change: impl Fn(&mut ChargeRecord, f64) -> Result<T, ChargeError>,
    ) -> Result<(T, ChargeRecord), ChargeError> {
        validate_scope(scope)?;
        let limits = self.current_limits().charges.clone();
        for _ in 0..UNHELD_TRIES {
            let now = self.db.read_lone(|tx| tx.now())?;
            let found = self.read_lone(|tx| -> io::Result<_> {
                Ok(tx.records()?.get(&TABLE, &[scope.into()])?)
            })?;
            let found = found.ok_or(ChargeError::NotFound)?;
            let mut record = ChargeRecord::from(found.row);
            let done = change(&mut record, now)?;
            let row = charge_row(&record, &limits)?;
            let written = self.db.write_records(|tx| -> Result<bool, ChargeError> {
                tx.records()?.hold(&[&*TABLE]).map_err(io::Error::from)?;
                let key = [scope.into()];
                match tx.records()?.update_if(&TABLE, &key, found.revision, &row) {
                    Ok(_) => Ok(true),
                    Err(error) if error.kind() == ErrorKind::Conflict => Ok(false),
                    Err(error) => Err(io::Error::from(error).into()),
                }
            })?;
            if written {
                return Ok((done, row.into()));
            }
        }
        self.write_charges(|tx, now| {
            let mut record = charge_in(tx, scope)?.ok_or(ChargeError::NotFound)?;
            let done = change(&mut record, now)?;
            let record = put_charge(tx, &record, &limits)?;
            Ok((done, record))
        })
    }
}

impl ChargeStore for SqlRegistry {
    fn claim_charge(
        &self,
        scope: &str,
        agent: &str,
        station: &str,
        ttl: Duration,
    ) -> Result<ChargeRecord, ChargeError> {
        validate_scope(scope)?;
        let limits = self.current_limits().charges.clone();
        self.write_charges(|tx, now| {
            let existing = charge_in(tx, scope)?;
            if existing.is_none() {
                let count = tx
                    .records()?
                    .count(&TABLE, &Filter::all())
                    .map_err(io::Error::from)?;
                if !limits.records.allows(count + 1) {
                    return Err(io::Error::other("too many charge records").into());
                }
            }
            let record = claim(existing, (scope, agent, station), ttl, now, &limits)?;
            Ok(put_charge(tx, &record, &limits)?)
        })
    }

    fn update_charge(
        &self,
        scope: &str,
        station: &str,
        fence: u64,
        renew: Option<Duration>,
        update: ChargeUpdate,
    ) -> Result<ChargeRecord, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| {
            apply(
                record,
                (station, fence),
                renew,
                update.clone(),
                now,
                &limits,
            )
        })
        .map(|((), record)| record)
    }

    fn request_charge_wake(
        &self,
        scope: &str,
        by: &str,
        note: &str,
    ) -> Result<ChargeControl, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| {
            add_control(record, by, note.into(), now, &limits)
        })
        .map(|(control, _)| control)
    }

    fn leave_resource_note(
        &self,
        scope: &str,
        by: &str,
        note: ResourceNote,
    ) -> Result<ChargeControl, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| {
            add_control(
                record,
                by,
                ControlNote::Resource(note.clone()),
                now,
                &limits,
            )
        })
        .map(|(control, _)| control)
    }

    fn send_charge_message(
        &self,
        scope: &str,
        by: &str,
        text: &str,
    ) -> Result<ChargeControl, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| {
            add_message(record, by, text, now, &limits)
        })
        .map(|(control, _)| control)
    }

    fn wake_charge_now(&self, scope: &str, by: &str) -> Result<ChargeWake, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| wake_now(record, by, now, &limits))
            .map(|(wake, _)| wake)
    }

    fn restart_charge(&self, scope: &str, by: &str) -> Result<ChargeWake, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| restart_now(record, by, now, &limits))
            .map(|(wake, _)| wake)
    }

    fn acknowledge_charge(&self, scope: &str, by: &str) -> Result<ChargeRecord, ChargeError> {
        let limits = self.current_limits().charges.clone();
        self.change_charge(scope, |record, now| acknowledge(record, by, now, &limits))
            .map(|((), record)| record)
    }

    fn charge(&self, scope: &str) -> io::Result<Option<ChargeRecord>> {
        validate_scope(scope)?;
        self.read_lone(|tx| charge_in(tx, scope))
    }

    /// One row a charge, and every reader asks for the board of them all.
    fn charges(&self) -> io::Result<Vec<ChargeRecord>> {
        let found = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx
                .records()?
                .find(&TABLE, &Filter::all(), &Order::by_key(), usize::MAX)?)
        })?;
        Ok(found.into_iter().map(|stored| stored.row.into()).collect())
    }
}
