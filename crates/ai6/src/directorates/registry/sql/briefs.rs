//! The brief queue, held briefs, Mission proposals and Source briefs, in tables of records
//! ([`brief_rows`](super::brief_rows), [`proposals`](super::proposals),
//! [`mission_book`](super::mission_book)).
//!
//! Every write of a brief takes the Registry's clock first, as does a write on a Run, which decides
//! on the brief's lease; then it holds the tables of records it writes, and reads. So one claimer at
//! a time counts what runs and takes a brief, and a holder whose lease went to another writes nothing.

use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

use coqui_db::records::{Expr, Filter, Order, Query};
use guatiao_serde::Serde;

use super::brief_rows::{
    self, BriefRow, ClearanceRow, HeldRow, LeaseRow, TranscriptRow, brief_in, found, is, is_leased,
    is_unread, no_lease, one_by_one, set_lease,
};
use super::db::Tx;
use super::mission_book::{
    self, allot_in, entered_in, issued_in, rename_in, retirement, tombstoned,
};
use super::proposals::{self, ProposalState, proposal_in};
use super::rows::{bounded, end, seconds};
use super::{SqlRegistry, row_limit};
use crate::directorates::m::vetting::{FindingKind, Vetting, content_digest};
use crate::directorates::registry::bona_fides::{self, proposal_provenance};
use crate::directorates::registry::brief_data::LeaseMeta;
use crate::directorates::registry::brief_state::BriefState;
use crate::directorates::registry::limits::{BriefLimits, RegistryLimits};
use crate::directorates::registry::mission_ids::{MissionEntry, MissionHandle};
use crate::directorates::registry::outcome::MissionOutcome;
use crate::directorates::registry::sources::{
    FinishedSourceBrief, Ingest, IntakeRoles, SOURCE_BRIEF_PREFIX, SourceItem, SourceStore,
    refresh_queued, source_brief, source_entry, source_provenance,
};
use crate::directorates::registry::store::{
    Brief, BriefSearch, BriefStore, FiledBrief, Lease, LeaseRecovery, MissionProposal, Reentry,
    asks_differently, current_handle, invalid_data, lost_outcome, newest_first, unix_time,
    validate_registry_key,
};
use crate::directorates::registry::subtree::{LeaseClaim, SubtreeGuard};
use crate::directorates::registry::vetting::{
    Clearance, HeldBrief, VettingStore, already_decided, check_actor, check_limit, check_settled,
    merge_clearance, not_queued, refused_outcome, too_many_held, withdrawn_outcome,
};

/// Holds the briefs, before anything a write decides on is read.
fn hold_briefs(tx: &mut Tx<'_>) -> io::Result<()> {
    Ok(tx.records()?.hold(&[&*brief_rows::TABLE])?)
}

/// As [`hold_briefs`], with `also` held beside them.
pub(super) fn hold_briefs_and(
    tx: &mut Tx<'_>,
    also: &[&dyn coqui_db::records::AnyTable],
) -> io::Result<()> {
    let mut tables: Vec<&dyn coqui_db::records::AnyTable> = vec![&*brief_rows::TABLE];
    tables.extend_from_slice(also);
    Ok(tx.records()?.hold(&tables)?)
}

/// As [`hold_briefs`], for a write that ends a Mission or starts it over: the transcripts too.
fn hold_filed(tx: &mut Tx<'_>) -> io::Result<()> {
    Ok(tx
        .records()?
        .hold(&[&*brief_rows::TABLE, &*brief_rows::TRANSCRIPTS])?)
}

/// As [`hold_briefs`], for a write that gives a Mission its handle: the book too.
fn hold_entered(tx: &mut Tx<'_>) -> io::Result<()> {
    Ok(tx.records()?.hold(&[
        &*brief_rows::TABLE,
        &*mission_book::IDS,
        &*mission_book::COUNTERS,
    ])?)
}

/// As [`hold_entered`], for a write that decides on a proposal.
fn hold_promoted(tx: &mut Tx<'_>) -> io::Result<()> {
    Ok(tx.records()?.hold(&[
        &*brief_rows::TABLE,
        &*mission_book::IDS,
        &*mission_book::COUNTERS,
        &*proposals::TABLE,
    ])?)
}

fn by_key(key: &str) -> Filter {
    Filter::eq("key", key)
}

/// `brief` as it is stored and the provenance kept beside it; refused past its limit, counted as
/// the JSON the file Registry writes.
fn sealed(
    brief: &Brief,
    limits: &BriefLimits,
) -> io::Result<(Brief, Option<bona_fides::Provenance>)> {
    let (record, provenance) = bona_fides::seal(brief)?;
    check_size(&record, limits)?;
    Ok((record, provenance))
}

fn check_size(record: &Brief, limits: &BriefLimits) -> io::Result<()> {
    if bounded(record, limits.record_bytes)? {
        Ok(())
    } else {
        Err(invalid_data("brief exceeds the size limit"))
    }
}

fn check_held_size(held: &HeldBrief, limits: &RegistryLimits) -> io::Result<()> {
    if bounded(held, limits.held_record_bytes())? {
        Ok(())
    } else {
        Err(invalid_data("held brief exceeds the size limit"))
    }
}

/// Keeps `row`, changed by the write `changed`.
fn put(tx: &mut Tx<'_>, mut row: BriefRow, changed: i64) -> io::Result<()> {
    row.changed = changed;
    tx.records()?.put(&brief_rows::TABLE, &row)?;
    Ok(())
}

/// Puts `brief` in the queue under a key no brief has.
fn enqueue(tx: &mut Tx<'_>, brief: &Brief, changed: i64, limits: &BriefLimits) -> io::Result<()> {
    let (record, provenance) = sealed(brief, limits)?;
    let row = BriefRow::queued(&record, provenance, changed);
    tx.records()?.insert(&brief_rows::TABLE, &row)?;
    Ok(())
}

/// Puts `brief` in place of the one `row` keeps, with the provenance it came with.
fn rewrite(row: &mut BriefRow, brief: &Brief, limits: &BriefLimits) -> io::Result<()> {
    let (record, provenance) = sealed(brief, limits)?;
    row.brief = brief_rows::AskRow::of(&record);
    row.provenance = provenance;
    row.provenance_spent = false;
    Ok(())
}

/// Queues `brief` again in place of the ended one `row` keeps: nothing of how that ended stays. The
/// caller holds the transcripts.
fn start_over(
    tx: &mut Tx<'_>,
    mut row: BriefRow,
    brief: &Brief,
    changed: i64,
    limits: &BriefLimits,
) -> io::Result<()> {
    rewrite(&mut row, brief, limits)?;
    row.state = BriefState::New;
    row.outcome = None;
    row.claims = 0;
    row.report_attempts = 0;
    row.reported = false;
    row.cancel_requested_at = None;
    tx.records()?
        .delete(&brief_rows::TRANSCRIPTS, &[row.key.as_str().into()])?;
    put(tx, row, changed)
}

fn brief_state(tx: &mut Tx<'_>, key: &str) -> io::Result<Option<String>> {
    let query = Query::table(&brief_rows::TABLE)
        .columns(&["state"])
        .filter(by_key(key));
    let found: Vec<(String,)> = tx.records()?.select(&query)?;
    Ok(found.into_iter().next().map(|(state,)| state))
}

/// What the brief `key` shows as its handle: the one it has now, else its key.
fn shown_in(tx: &mut Tx<'_>, key: &str) -> io::Result<Option<MissionHandle>> {
    let query = Query::table(&brief_rows::TABLE)
        .columns(&["brief_handle"])
        .filter(by_key(key));
    let found: Vec<(Option<String>,)> = tx.records()?.select(&query)?;
    Ok(found
        .into_iter()
        .next()
        .map(|(handle,)| MissionHandle::new(key, handle.unwrap_or_else(|| key.to_owned()))))
}

/// The queue in the Registry's order: priority, creation time, key.
fn queue() -> Query {
    Query::table(&brief_rows::TABLE)
        .filter(is(BriefState::New))
        .order(Order::desc("brief_priority").then_asc("brief_created"))
}

fn too_many_queued(limits: &BriefLimits) -> io::Error {
    invalid_data(format!(
        "Registry has more than {} queued briefs",
        limits.records
    ))
}

/// The briefs `rows` keep that a Station can take, in their order.
fn takeable(rows: &[BriefRow]) -> Vec<Brief> {
    rows.iter()
        .map(BriefRow::brief)
        .filter(|brief| brief.validate().is_ok())
        .collect()
}

/// The queued briefs in the Registry's order.
fn queued(tx: &mut Tx<'_>, limits: &BriefLimits) -> io::Result<Vec<Brief>> {
    let query = queue().limit(past(limits));
    let rows = match found(tx, &query)? {
        Some(rows) => rows,
        None => one_by_one(tx, &query)?,
    };
    if !limits.records.allows(rows.len()) {
        return Err(too_many_queued(limits));
    }
    Ok(takeable(&rows))
}

/// One more than the queue may hold.
fn past(limits: &BriefLimits) -> u64 {
    row_limit(limits.records).saturating_add(1).unsigned_abs()
}

/// The queued brief a claim takes: the one of this key, else the first of the queue.
fn next_queued(
    tx: &mut Tx<'_>,
    key: Option<&str>,
    limits: &BriefLimits,
) -> io::Result<Option<BriefRow>> {
    let key = match key {
        Some(key) => key.to_owned(),
        None => match queued(tx, limits)?.first() {
            Some(brief) => brief.key(),
            None => return Ok(None),
        },
    };
    if limits.records.get().is_some()
        && !limits.records.allows(
            tx.records()?
                .count(&brief_rows::TABLE, &is(BriefState::New))?,
        )
    {
        return Err(too_many_queued(limits));
    }
    let row = match tx.records()?.get(&brief_rows::TABLE, &[key.into()]) {
        Ok(found) => found.map(|stored| stored.row),
        // One that does not read is passed over, as a listing of the queue does.
        Err(error) if is_unread(&error) => None,
        Err(error) => return Err(error.into()),
    };
    Ok(row.filter(|row| row.state == BriefState::New && row.record().validate().is_ok()))
}

pub(super) fn lease_in(tx: &mut Tx<'_>, key: &str) -> io::Result<Option<Lease>> {
    Ok(brief_rows::leases(tx, by_key(key))?.into_iter().next())
}

fn check_lease_request(station: &str, duration: Duration) -> io::Result<()> {
    if station.trim().is_empty() || duration.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a Registry lease needs a station and positive duration",
        ));
    }
    Ok(())
}

/// Refuses for the first cap that the Missions running now reach. The operation and the Mission of
/// each lease are all it reads, from an index.
fn capped(tx: &mut Tx<'_>, guard: &SubtreeGuard) -> io::Result<Option<LeaseClaim>> {
    if guard.is_empty() {
        return Ok(None);
    }
    let query = Query::table(&brief_rows::TABLE)
        .columns(&["lease_operation", "lease_mission_id"])
        .filter(is_leased().and(Filter::not_null("lease_operation")));
    let running: Vec<(Option<String>, Option<String>)> = tx.records()?.select(&query)?;
    let running: Vec<(Option<&str>, Option<&str>)> = running
        .iter()
        .map(|(operation, mission)| (operation.as_deref(), mission.as_deref()))
        .collect();
    Ok(guard.refusal_of(&running).map(LeaseClaim::Capped))
}

/// Whether `lease` is still the one on its brief, which is claimed, and has lapsed at `now`.
fn lapsed(tx: &mut Tx<'_>, lease: &Lease, now: f64) -> io::Result<bool> {
    let claimed = by_key(lease.key()).and(is(BriefState::Claimed));
    Ok(lease.expires < now && brief_rows::leases(tx, claimed)?.first() == Some(lease))
}

/// How a brief ended: what [`finish_row`] files with it.
struct Ending<'a> {
    outcome: &'a MissionOutcome,
    ok: bool,
    transcript: Option<&'a [u8]>,
}

impl<'a> Ending<'a> {
    fn without_transcript(outcome: &'a MissionOutcome, ok: bool) -> Self {
        Self {
            outcome,
            ok,
            transcript: None,
        }
    }
}

/// Files `brief` as done or failed over the `row` its key has, keeping the claimed copy when there
/// is one, and ends its lease. The caller holds the briefs and the transcripts.
fn finish_row(
    tx: &mut Tx<'_>,
    row: Option<BriefRow>,
    brief: &Brief,
    ending: &Ending<'_>,
    changed: i64,
    limits: &BriefLimits,
) -> io::Result<()> {
    let mut row = match row {
        Some(row) if row.state == BriefState::Claimed => row,
        found => {
            let (record, provenance) = sealed(brief, limits)?;
            let mut row = found.unwrap_or_else(|| BriefRow::queued(&record, None, changed));
            row.brief = brief_rows::AskRow::of(&record);
            if row.provenance.is_none() || row.provenance_spent {
                row.provenance = provenance;
            }
            row
        }
    };
    // The provenance is spent: a brief queued again under this key by hand finds none.
    row.provenance_spent = true;
    row.state = if ending.ok {
        BriefState::Done
    } else {
        BriefState::Failed
    };
    row.outcome = Some(Serde::new(ending.outcome.clone()));
    // Only a Source's brief owes a report; a key does not say which it is.
    row.reported = !brief.source.starts_with(SOURCE_BRIEF_PREFIX);
    row.cancel_requested_at = None;
    row.held = None;
    row.lease = None;
    if let Some(transcript) = ending.transcript {
        let filed = TranscriptRow {
            key: row.key.clone(),
            transcript: guatiao::Bytes(transcript.to_vec()),
        };
        tx.records()?.put(&brief_rows::TRANSCRIPTS, &filed)?;
    }
    put(tx, row, changed)
}

impl SqlRegistry {
    /// The briefs `query` answers that read, in its order.
    fn briefs(&self, query: &Query) -> io::Result<Vec<BriefRow>> {
        match self.read_lone(|tx| found(tx, query))? {
            Some(rows) => Ok(rows),
            None => self.read(|tx| one_by_one(tx, query)),
        }
    }

    /// [`BriefStore::finish`], and with `run` also [`BriefStore::finish_run`]: the Run and the
    /// brief's window are read in the transaction that files the outcome.
    fn finish_checked(
        &self,
        brief: &Brief,
        ending: &Ending<'_>,
        station: Option<&str>,
        run: Option<&str>,
    ) -> io::Result<bool> {
        if let Some(run) = run {
            crate::directorates::registry::runs::validate_run_id(run, &self.current_limits().runs)?;
        }
        self.write(|tx, changed| {
            hold_filed(tx)?;
            let key = brief.key();
            let row = brief_in(tx, &key)?;
            if let Some(run) = run {
                let queued_for = row.as_ref().map_or_else(|| brief.clone(), BriefRow::record);
                let record = super::runs::run_in(tx, run)?;
                if !crate::directorates::registry::store::run_answers_window(
                    record.as_ref(),
                    &key,
                    &queued_for,
                ) {
                    return Ok(false);
                }
            }
            if let Some(station) = station
                && !row
                    .as_ref()
                    .is_some_and(|row| row.state == BriefState::Claimed && row.is_held_by(station))
            {
                return Ok(false);
            }
            let limits = &self.current_limits().briefs;
            finish_row(tx, row, brief, ending, changed, limits)?;
            Ok(true)
        })
    }
}

#[cfg(test)]
impl SqlRegistry {
    /// Puts the row an integration would write for `record`, whatever its state; a record that is
    /// no brief leaves a row that does not read.
    fn drop_row(&self, key: &str, record: &str, change: impl Fn(&mut BriefRow)) {
        let read = serde_json::from_str::<Brief>(record);
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let mut brief: Brief = read.as_ref().cloned().unwrap_or_else(|_| {
                serde_json::from_str(r#"{"title":"Unreadable"}"#).expect("a brief")
            });
            brief.provenance = None;
            let mut row =
                brief_in(tx, key)?.unwrap_or_else(|| BriefRow::queued(&brief, None, changed));
            key.clone_into(&mut row.key);
            row.brief = brief_rows::AskRow::of(&brief);
            change(&mut row);
            put(tx, row, changed)?;
            if read.is_err() {
                spoil(tx, key, "brief_tags")?;
            }
            Ok::<_, io::Error>(())
        })
        .unwrap();
    }

    pub(crate) fn drop_brief(&self, key: &str, record: &str) {
        self.drop_row(key, record, |row| {
            row.state = BriefState::New;
            row.lease = None;
        });
    }

    /// Files `brief` and `outcome` in `state` (`done` or `failed`), as an older Station left them; a
    /// text that is not what it should be leaves a column that does not read.
    pub(crate) fn drop_filed(&self, key: &str, state: &str, brief: &str, outcome: &str) {
        let read = serde_json::from_str::<MissionOutcome>(outcome).ok();
        // What an earlier call spoiled is written anew.
        self.write(|tx, _| {
            tx.execute(
                "DELETE FROM ai6_rec_briefs WHERE key = $1 AND state IN ('done', 'failed')",
                &[key.into()],
            )
        })
        .unwrap();
        self.drop_row(key, brief, |row| {
            row.state = if state == "done" {
                BriefState::Done
            } else {
                BriefState::Failed
            };
            row.outcome = read.clone().map(Serde::new);
        });
        if read.is_none() {
            self.write(|tx, _| spoil(tx, key, "outcome")).unwrap();
        }
    }

    /// The outcome filed under `key` in the form a store of files keeps it.
    pub(crate) fn stored_outcome(&self, key: &str) -> Option<String> {
        let row = self.read_lone(|tx| brief_in(tx, key)).unwrap()?;
        row.outcome
            .map(|outcome| super::to_json(&outcome.0).unwrap())
    }

    /// The brief under `key` in the form a store of files keeps it, in whatever state it is.
    pub(crate) fn stored_brief(&self, key: &str) -> Option<String> {
        let row = self.read_lone(|tx| brief_in(tx, key)).unwrap()?;
        Some(super::to_json(&row.record()).unwrap())
    }

    /// The metadata of the lease of `key` in the form a store of files keeps it.
    pub(crate) fn stored_lease_meta(&self, key: &str) -> Option<String> {
        let lease = self.lease(key).unwrap()?;
        Some(super::to_json(lease.meta()).unwrap())
    }
}

/// Leaves `column` of the brief `key` with bytes that are no value.
#[cfg(test)]
pub(super) fn spoil(tx: &mut Tx<'_>, key: &str, column: &str) -> io::Result<()> {
    tx.execute(
        &format!("UPDATE ai6_rec_briefs SET {column} = $2 WHERE key = $1"),
        &[key.into(), super::db::Value::Bytes(b"\xff".to_vec())],
    )
    .map(drop)
}

/// Promotes a pending proposal inside the caller's write transaction, recording
/// `received_by` in the promoted brief's provenance.
fn promote_in(
    tx: &mut Tx<'_>,
    changed: i64,
    operation: &str,
    proposal_id: &str,
    received_by: &str,
    limits: &BriefLimits,
) -> io::Result<Brief> {
    let (state, proposal) = proposal_in(tx, operation, proposal_id)?.ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "Mission proposal does not exist")
    })?;
    match state {
        ProposalState::Approved => {
            let mut brief = proposal.brief;
            let entry = MissionEntry::proposal(operation, proposal_id);
            if let Some(name) = entry.book_name()
                && let Some(entered) = entered_in(tx, &name)?
            {
                brief.enter_as(entered);
            }
            return Ok(brief_in(tx, &brief.key())?.map_or(brief, |row| row.brief()));
        }
        ProposalState::Rejected => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Mission proposal has already been rejected",
            ));
        }
        ProposalState::Pending => {}
    }
    let mut brief = proposal.brief.clone();
    brief.enter_as(allot_in(
        tx,
        &MissionEntry::proposal(operation, proposal_id),
        limits,
    )?);
    match brief_in(tx, &brief.key())? {
        Some(row) if row.state == BriefState::New => {
            let record = row.record();
            brief.handle.clone_from(&record.handle);
            if record != brief {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Mission proposal brief conflicts with queued intake",
                ));
            }
            brief = row.brief();
        }
        Some(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Mission proposal brief already exists in a terminal intake state",
            ));
        }
        None => {
            brief.provenance = Some(proposal_provenance(&proposal, &brief, received_by));
            enqueue(tx, &brief, changed, limits)?;
        }
    }
    proposals::decide(tx, operation, proposal_id, ProposalState::Approved)?;
    Ok(brief)
}

impl BriefStore for SqlRegistry {
    fn submit_mission_proposal(&self, proposal: &MissionProposal) -> io::Result<()> {
        proposal.validate()?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*proposals::TABLE])?;
            let mut stored = proposal.clone();
            stored.vetting = None;
            if let Some((_, existing)) = proposal_in(tx, &proposal.operation_id, &proposal.id)? {
                stored.created_at = existing.created_at;
                stored.vetting.clone_from(&existing.vetting);
                if existing == stored {
                    return Ok(());
                }
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Mission proposal identity already has different content",
                ));
            }
            let most = self.current_limits().proposals.records;
            if !most.allows(proposals::count_pending(tx, &proposal.operation_id)? + 1) {
                return Err(invalid_data(format!(
                    "Operation has reached the {most} pending Mission proposal limit"
                )));
            }
            stored.created_at = unix_time()?;
            proposals::put_pending(tx, &stored, &self.current_limits().proposals)
        })
    }

    fn list_mission_proposals(
        &self,
        operation: &str,
        limit: usize,
    ) -> io::Result<Vec<MissionProposal>> {
        validate_registry_key(operation)?;
        let most = self.current_limits().proposals.results;
        if limit == 0 || !most.allows(limit) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Mission proposal result limit must be between 1 and {most}"),
            ));
        }
        match self.read_lone(|tx| proposals::oldest_pending(tx, operation, limit))? {
            Some(proposals) => Ok(proposals),
            None => self.read(|tx| proposals::pending_one_by_one(tx, operation, limit)),
        }
    }

    fn promote_mission_proposal(
        &self,
        operation: &str,
        proposal_id: &str,
        received_by: &str,
    ) -> io::Result<Brief> {
        validate_registry_key(operation)?;
        validate_registry_key(proposal_id)?;
        self.write(|tx, changed| {
            hold_promoted(tx)?;
            let limits = &self.current_limits().briefs;
            promote_in(tx, changed, operation, proposal_id, received_by, limits)
        })
    }

    fn reject_mission_proposal(
        &self,
        operation: &str,
        proposal_id: &str,
    ) -> io::Result<MissionProposal> {
        validate_registry_key(operation)?;
        validate_registry_key(proposal_id)?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*proposals::TABLE])?;
            let (state, proposal) = proposal_in(tx, operation, proposal_id)?.ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "Mission proposal does not exist")
            })?;
            match state {
                ProposalState::Rejected => Ok(proposal),
                ProposalState::Approved => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Mission proposal has already been approved",
                )),
                ProposalState::Pending => {
                    proposals::decide(tx, operation, proposal_id, ProposalState::Rejected)?;
                    Ok(proposal)
                }
            }
        })
    }

    fn set_proposal_vetting(
        &self,
        operation: &str,
        proposal_id: &str,
        vetting: &Vetting,
    ) -> io::Result<MissionProposal> {
        validate_registry_key(operation)?;
        validate_registry_key(proposal_id)?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*proposals::TABLE])?;
            let mut proposal = match proposal_in(tx, operation, proposal_id)? {
                Some((ProposalState::Pending, proposal)) => proposal,
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "Mission proposal is not pending",
                    ));
                }
            };
            proposal.vetting = Some(vetting.clone());
            proposals::put_pending(tx, &proposal, &self.current_limits().proposals)?;
            Ok(proposal)
        })
    }

    fn list_new(&self) -> io::Result<Vec<Brief>> {
        let limits = &self.current_limits().briefs;
        let rows = self.briefs(&queue().limit(past(limits)))?;
        if !limits.records.allows(rows.len()) {
            return Err(too_many_queued(limits));
        }
        Ok(takeable(&rows))
    }

    fn submit_brief(&self, brief: &Brief) -> io::Result<()> {
        brief.validate()?;
        let key = brief.key();
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            if let Some(state) = brief_state(tx, &key)? {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("brief {key} already exists in {state}"),
                ));
            }
            enqueue(tx, brief, changed, &self.current_limits().briefs)
        })
    }

    fn allot_mission_id(&self, entry: &MissionEntry) -> io::Result<MissionHandle> {
        self.write(|tx, _| {
            tx.records()?
                .hold(&[&*mission_book::IDS, &*mission_book::COUNTERS])?;
            allot_in(tx, entry, &self.current_limits().briefs)
        })
    }

    fn entered_mission_id(&self, entry: &MissionEntry) -> io::Result<Option<String>> {
        let Some(name) = entry.book_name() else {
            return Ok(None);
        };
        self.read_lone(|tx| Ok(entered_in(tx, &name)?.map(|entered| entered.mission_id)))
    }

    fn resolve_mission(&self, id: &str) -> io::Result<Option<MissionHandle>> {
        if validate_registry_key(id).is_err() {
            return Ok(None);
        }
        self.read(|tx| {
            // A handle first: a brief dropped by hand may go by a key that reads as one.
            if let Some(issued) = issued_in(tx, id)? {
                let current = shown_in(tx, &issued.mission_id)?;
                return Ok(Some(current.unwrap_or(issued)));
            }
            shown_in(tx, id)
        })
    }

    fn rename_mission(&self, mission_id: &str, handle: &str) -> io::Result<MissionHandle> {
        validate_registry_key(mission_id)?;
        self.write(|tx, changed| {
            hold_entered(tx)?;
            let mut row = brief_in(tx, mission_id)?.ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "no Mission has this UID")
            })?;
            let limits = self.current_limits();
            let current = current_handle(&row.record())?;
            let renamed = rename_in(tx, &current, handle, &limits.briefs)?;
            row.brief.handle = Some(renamed.handle.clone());
            check_size(&row.record(), &limits.briefs)?;
            if let Some(held) = row.held_brief() {
                check_held_size(&held, &limits)?;
            }
            put(tx, row, changed)?;
            Ok(renamed)
        })
    }

    fn enter_brief(&self, brief: &Brief, entry: &MissionEntry) -> io::Result<Brief> {
        brief.validate()?;
        self.write(|tx, changed| {
            hold_entered(tx)?;
            let limits = &self.current_limits().briefs;
            let mut entered = brief.clone();
            entered.enter_as(allot_in(tx, entry, limits)?);
            let key = entered.key();
            if tombstoned(tx, &key)? {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("Mission {key} was deleted"),
                ));
            }
            if let Some(state) = brief_state(tx, &key)? {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("brief {key} already exists in {state}"),
                ));
            }
            enqueue(tx, &entered, changed, limits)?;
            Ok(entered)
        })
    }

    fn reenter_brief(
        &self,
        brief: &Brief,
        entry: &MissionEntry,
        again: &dyn Fn(&Brief) -> bool,
    ) -> io::Result<Reentry> {
        brief.validate()?;
        let Some(name) = entry.book_name() else {
            return Ok(Reentry::Unknown);
        };
        self.write(|tx, changed| {
            hold_filed(tx)?;
            let Some(mission) = entered_in(tx, &name)? else {
                return Ok(Reentry::Unknown);
            };
            let mut entered = brief.clone();
            entered.enter_as(mission);
            let Some(row) = brief_in(tx, &entered.key())? else {
                return Ok(Reentry::Unknown);
            };
            let filed = row.filed(row.brief_as_it_came())?;
            if !row.state.is_over() || !again(&filed.brief) {
                return Ok(Reentry::Unchanged(Box::new(filed)));
            }
            start_over(tx, row, &entered, changed, &self.current_limits().briefs)?;
            Ok(Reentry::Queued(Box::new(entered)))
        })
    }

    fn requeue_failed(&self, key: &str, queued: &dyn Fn(&Brief) -> Brief) -> io::Result<Reentry> {
        validate_registry_key(key)?;
        self.write(|tx, changed| {
            hold_filed(tx)?;
            let Some(row) = brief_in(tx, key)? else {
                return Ok(Reentry::Unknown);
            };
            let filed = row.filed(row.brief_as_it_came())?;
            if row.state != BriefState::Failed {
                return Ok(Reentry::Unchanged(Box::new(filed)));
            }
            let mut entered = queued(&filed.brief);
            entered.mission_id = filed.brief.mission_id.clone();
            entered.handle = filed.brief.handle.clone();
            entered.validate()?;
            if entered.key() != key {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "a requeued brief keeps its Mission's key",
                ));
            }
            start_over(tx, row, &entered, changed, &self.current_limits().briefs)?;
            Ok(Reentry::Queued(Box::new(entered)))
        })
    }

    fn reclaim_finished(
        &self,
        key: &str,
        station: &str,
        duration: Duration,
        meta: LeaseMeta,
    ) -> io::Result<Option<Lease>> {
        validate_registry_key(key)?;
        check_lease_request(station, duration)?;
        self.write(|tx, changed| {
            hold_filed(tx)?;
            let Some(row) = brief_in(tx, key)? else {
                return Ok(None);
            };
            if !row.state.is_over() {
                return Ok(None);
            }
            let brief = row.filed(row.brief_as_it_came())?.brief;
            let number = u32::try_from(row.claims)
                .ok()
                .and_then(|previous| previous.checked_add(1))
                .ok_or_else(|| invalid_data("Registry attempt count is exhausted"))?;
            start_over(tx, row, &brief, changed, &self.current_limits().briefs)?;
            let expires = end(tx.now()? + duration.as_secs_f64())?;
            let lease = LeaseRow::new(station.to_owned(), expires, number, meta);
            let taken = set_lease(
                tx,
                &by_key(key).and(is(BriefState::New)),
                &lease,
                &[
                    ("state", Expr::value(BriefState::Claimed.as_str())),
                    ("claims", Expr::value(number)),
                    ("changed", Expr::value(changed)),
                ],
            )?;
            if taken != 1 {
                return Err(io::Error::other(
                    "a finished brief could not be claimed again",
                ));
            }
            Ok(Some(lease.lease(key)?))
        })
    }

    fn retarget_queued_brief(&self, brief: &Brief, entry: &MissionEntry) -> io::Result<bool> {
        brief.validate()?;
        let Some(name) = entry.book_name() else {
            return Ok(false);
        };
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let Some(mission) = entered_in(tx, &name)? else {
                return Ok(false);
            };
            let mut entered = brief.clone();
            entered.enter_as(mission);
            let Some(mut row) = brief_in(tx, &entered.key())? else {
                return Ok(false);
            };
            let filed = row.filed(row.brief_as_it_came())?;
            if row.state != BriefState::New || !asks_differently(&filed.brief, &entered) {
                return Ok(false);
            }
            rewrite(&mut row, &entered, &self.current_limits().briefs)?;
            put(tx, row, changed)?;
            Ok(true)
        })
    }

    fn append_agent_loadouts(&self, agents: &[String]) -> io::Result<u64> {
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let query = Query::table(&brief_rows::TABLE)
                .filter(
                    is(BriefState::New)
                        .or(is(BriefState::Claimed))
                        .and(Filter::not_null("brief_agent")),
                )
                .order(Order::by_key());
            let rows = match found(tx, &query)? {
                Some(rows) => rows,
                None => one_by_one(tx, &query)?,
            };
            let mut appended = 0;
            for mut row in rows {
                let mut brief = row.record();
                let Some(agent) = brief.agent.clone().filter(|agent| agents.contains(agent)) else {
                    continue;
                };
                if !brief.data.append_loadout(&agent) {
                    continue;
                }
                check_size(&brief, &self.current_limits().briefs)?;
                row.brief = brief_rows::AskRow::of(&brief);
                put(tx, row, changed)?;
                appended += 1;
            }
            Ok(appended)
        })
    }

    fn claim_new(&self, key: Option<&str>) -> io::Result<Option<Brief>> {
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let Some(row) = next_queued(tx, key, &self.current_limits().briefs)? else {
                return Ok(None);
            };
            tx.records()?.update_where(
                &brief_rows::TABLE,
                &by_key(&row.key).and(is(BriefState::New)),
                &[
                    ("state", Expr::value(BriefState::Claimed.as_str())),
                    ("changed", Expr::value(changed)),
                ],
            )?;
            Ok(Some(row.brief()))
        })
    }

    fn claim_with_lease_within(
        &self,
        key: Option<&str>,
        station: &str,
        duration: Duration,
        meta: LeaseMeta,
        guard: &SubtreeGuard,
    ) -> io::Result<LeaseClaim> {
        check_lease_request(station, duration)?;
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let Some(row) = next_queued(tx, key, &self.current_limits().briefs)? else {
                return Ok(LeaseClaim::Empty);
            };
            // Counted under the locks every claim takes, so a racing Station sees this one.
            if let Some(refusal) = capped(tx, guard)? {
                return Ok(refusal);
            }
            let number = u32::try_from(row.claims)
                .ok()
                .and_then(|previous| previous.checked_add(1))
                .ok_or_else(|| invalid_data("Registry attempt count is exhausted"))?;
            let expires = end(tx.now()? + duration.as_secs_f64())?;
            let lease = LeaseRow::new(station.to_owned(), expires, number, meta);
            let taken = set_lease(
                tx,
                &by_key(&row.key).and(is(BriefState::New)),
                &lease,
                &[
                    ("state", Expr::value(BriefState::Claimed.as_str())),
                    ("claims", Expr::value(number)),
                    ("changed", Expr::value(changed)),
                ],
            )?;
            // Nobody else writes a brief while this transaction holds them.
            if taken != 1 {
                return Err(io::Error::other(
                    "a queued brief left the queue while it was being claimed",
                ));
            }
            Ok(LeaseClaim::Leased(lease.lease(&row.key)?))
        })
    }

    fn lease(&self, key: &str) -> io::Result<Option<Lease>> {
        validate_registry_key(key)?;
        self.read_lone(|tx| lease_in(tx, key))
    }

    fn filed_brief(&self, key: &str) -> io::Result<Option<FiledBrief>> {
        validate_registry_key(key)?;
        self.read_lone(|tx| brief_in(tx, key))?
            .map(|row| row.filed(row.as_filed()))
            .transpose()
    }

    fn refile_lost(
        &self,
        key: &str,
        outcome: &MissionOutcome,
        ok: bool,
        run: Option<&str>,
    ) -> io::Result<bool> {
        validate_registry_key(key)?;
        if let Some(run) = run {
            crate::directorates::registry::runs::validate_run_id(run, &self.current_limits().runs)?;
        }
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let Some(mut row) = brief_in(tx, key)? else {
                return Ok(false);
            };
            let filed = row.filed(row.brief())?;
            if row.state != BriefState::Failed
                || !filed.outcome.as_ref().is_some_and(MissionOutcome::is_lost)
            {
                return Ok(false);
            }
            if let Some(run) = run
                && !crate::directorates::registry::store::run_answers_window(
                    super::runs::run_in(tx, run)?.as_ref(),
                    key,
                    &filed.brief,
                )
            {
                return Ok(false);
            }
            if ok {
                row.state = BriefState::Done;
            }
            row.outcome = Some(Serde::new(outcome.clone()));
            put(tx, row, changed)?;
            Ok(true)
        })
    }

    fn filed_briefs(&self, operation: &str, limit: usize) -> io::Result<Vec<FiledBrief>> {
        let query = Query::table(&brief_rows::TABLE)
            .filter(Filter::eq("brief_operation", operation))
            .order(Order::desc("brief_created").then_desc("key"))
            .limit(limit as u64);
        let found = self
            .briefs(&query)?
            .iter()
            .filter_map(|row| row.filed(row.as_filed()).ok())
            .collect();
        Ok(newest_first(found, limit))
    }

    fn search_briefs(&self, search: &BriefSearch, limit: usize) -> io::Result<Vec<FiledBrief>> {
        let named = match &search.handle {
            Some(handle) => self.resolve_mission(handle)?.map(|found| found.mission_id),
            None => None,
        };
        // What a column answers narrows the briefs read; the rest is looked for in each.
        let mut asked = Filter::all();
        for (column, wanted) in [
            ("state", search.state.map(BriefState::as_str)),
            ("brief_operation", search.operation.as_deref()),
            ("brief_agent", search.agent.as_deref()),
        ] {
            if let Some(wanted) = wanted {
                asked = asked.and(Filter::eq(column, wanted));
            }
        }
        let query = Query::table(&brief_rows::TABLE)
            .filter(asked)
            .order(Order::desc("changed").then_desc("key"))
            .limit(row_limit(search.scan).unsigned_abs());
        let found = self
            .briefs(&query)?
            .iter()
            .filter_map(|row| row.filed(row.as_filed()).ok())
            .filter(|filed| search.matches(filed, named.as_deref()))
            .collect();
        Ok(newest_first(found, limit))
    }

    fn read_claimed(&self, key: &str) -> io::Result<Option<Brief>> {
        validate_registry_key(key)?;
        self.read_lone(|tx| brief_in(tx, key))?
            .filter(|row| row.state == BriefState::Claimed)
            .map(|row| {
                let brief = row.brief();
                brief.validate()?;
                Ok(brief)
            })
            .transpose()
    }

    fn leases(&self) -> io::Result<Vec<Lease>> {
        self.read_lone(|tx| brief_rows::leases(tx, is(BriefState::Claimed)))
    }

    fn renew(&self, key: &str, station: &str, duration: Duration) -> io::Result<bool> {
        validate_registry_key(key)?;
        check_lease_request(station, duration)?;
        self.write(|tx, _| {
            hold_briefs(tx)?;
            let expires = end(tx.now()? + duration.as_secs_f64())?;
            let renewed = tx.records()?.update_where(
                &brief_rows::TABLE,
                &by_key(key)
                    .and(is(BriefState::Claimed))
                    .and(Filter::eq("lease_station", station)),
                &[("lease_expires", Expr::value(expires))],
            )?;
            Ok(renewed == 1)
        })
    }

    fn expired(&self) -> io::Result<Vec<Lease>> {
        let now = self.db.dialect().now_expr();
        self.read_lone(|tx| brief_rows::lapsed_leases(tx, now))
    }

    fn recover(&self, lease: &Lease, max_runs: u32, by: &str) -> io::Result<Option<LeaseRecovery>> {
        validate_registry_key(lease.key())?;
        self.write(|tx, changed| {
            hold_filed(tx)?;
            let now = tx.now()?;
            if !lapsed(tx, lease, now)? {
                return Ok(None);
            }
            if lease.number() < max_runs {
                let mut set = no_lease();
                set.push(("state", Expr::value(BriefState::New.as_str())));
                set.push(("changed", Expr::value(changed)));
                tx.records()?
                    .update_where(&brief_rows::TABLE, &by_key(lease.key()), &set)?;
                return Ok(Some(LeaseRecovery::Requeued));
            }
            let key = [lease.key().into()];
            let row = match tx.records()?.get(&brief_rows::TABLE, &key) {
                Ok(Some(stored)) => stored.row,
                Ok(None) => return Err(invalid_data("claimed brief vanished")),
                Err(error) if is_unread(&error) => return Ok(None),
                Err(error) => return Err(error.into()),
            };
            let brief = row.record();
            if brief.validate().is_err() {
                return Ok(None);
            }
            let outcome = lost_outcome(lease, by);
            let ending = Ending::without_transcript(&outcome, false);
            let limits = &self.current_limits().briefs;
            finish_row(tx, Some(row), &brief, &ending, changed, limits)?;
            Ok(Some(LeaseRecovery::Failed))
        })
    }

    fn hand_over(
        &self,
        lease: &Lease,
        station: &str,
        duration: Duration,
        meta: LeaseMeta,
    ) -> io::Result<Option<Lease>> {
        validate_registry_key(lease.key())?;
        check_lease_request(station, duration)?;
        self.write(|tx, _| {
            hold_briefs(tx)?;
            let now = tx.now()?;
            if !lapsed(tx, lease, now)? {
                return Ok(None);
            }
            let handed = LeaseRow::new(
                station.to_owned(),
                end(now + duration.as_secs_f64())?,
                lease.number,
                lease.meta.clone().merged(meta),
            );
            set_lease(tx, &by_key(lease.key()), &handed, &[])?;
            handed.lease(lease.key()).map(Some)
        })
    }

    fn finish(
        &self,
        brief: &Brief,
        outcome: &MissionOutcome,
        ok: bool,
        transcript: Option<&[u8]>,
        station: Option<&str>,
    ) -> io::Result<bool> {
        let ending = Ending {
            outcome,
            ok,
            transcript,
        };
        self.finish_checked(brief, &ending, station, None)
    }

    fn finish_run(
        &self,
        brief: &Brief,
        outcome: &MissionOutcome,
        ok: bool,
        transcript: Option<&[u8]>,
        station: Option<&str>,
        run: &str,
    ) -> io::Result<bool> {
        let ending = Ending {
            outcome,
            ok,
            transcript,
        };
        self.finish_checked(brief, &ending, station, Some(run))
    }

    fn request_cancel(&self, key: &str, at: f64) -> io::Result<bool> {
        validate_registry_key(key)?;
        if !at.is_finite() || at < 0.0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a cancel time must be Unix seconds",
            ));
        }
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let asked = Expr::column("cancel_requested_at").coalesce(Expr::value(end(at)?));
            let cancelled = tx.records()?.update_where(
                &brief_rows::TABLE,
                &by_key(key).and(is(BriefState::Claimed)),
                &[
                    ("cancel_requested_at", asked),
                    ("changed", Expr::value(changed)),
                ],
            )?;
            Ok(cancelled > 0)
        })
    }

    fn cancel_requests(&self) -> io::Result<BTreeMap<String, f64>> {
        let query = Query::table(&brief_rows::TABLE)
            .columns(&["key", "cancel_requested_at"])
            .filter(is(BriefState::Claimed).and(Filter::not_null("cancel_requested_at")));
        let found: Vec<(String, guatiao::Timestamp)> =
            self.read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.select(&query)?) })?;
        Ok(found
            .into_iter()
            .map(|(key, at)| (key, seconds(at)))
            .collect())
    }
}

impl SourceStore for SqlRegistry {
    fn source_cursor(&self, operation: &str, provider: &str) -> io::Result<Option<String>> {
        self.cursor_of(operation, provider)
    }

    fn source_cursors_of(
        &self,
        operation: &str,
        providers: &[&str],
    ) -> io::Result<Vec<Option<String>>> {
        self.cursors_of(operation, providers)
    }

    fn source_cursor_updated(&self, operation: &str, provider: &str) -> io::Result<Option<f64>> {
        self.cursor_set_at(operation, provider)
    }

    fn set_source_cursor(&self, operation: &str, provider: &str, cursor: &str) -> io::Result<()> {
        self.set_cursor(operation, provider, cursor)
    }

    fn ingest_source_item_as(
        &self,
        operation: &str,
        provider: &str,
        item: &SourceItem,
        received_by: &str,
        roles: IntakeRoles<'_>,
    ) -> io::Result<Ingest> {
        let mut brief = source_brief(operation, provider, item, &self.current_limits().sources);
        brief.role = roles.first();
        roles.assign(&mut brief);
        brief.validate()?;
        self.write(|tx, changed| {
            hold_entered(tx)?;
            let limits = &self.current_limits().briefs;
            let mut brief = brief.clone();
            let entry = source_entry(operation, provider, item);
            brief.enter_as(allot_in(tx, &entry, limits)?);
            brief.provenance = Some(source_provenance(provider, item, &brief, received_by));
            let key = brief.key();
            if let Some(reason) = retirement(tx, &key)? {
                return Ok(Ingest::Retired(reason));
            }
            let Some(mut row) = brief_in(tx, &key)? else {
                enqueue(tx, &brief, changed, limits)?;
                return Ok(Ingest::Queued);
            };
            match row.state {
                BriefState::Done => return Ok(Ingest::Finished),
                BriefState::Failed => return Ok(Ingest::Failed),
                BriefState::Claimed | BriefState::Held => return Ok(Ingest::InFlight),
                BriefState::New => {}
            }
            let outcome = refresh_queued(&mut brief, row.record(), roles);
            if outcome == Ingest::Updated {
                rewrite(&mut row, &brief, limits)?;
                put(tx, row, changed)?;
            }
            Ok(outcome)
        })
    }

    fn unreported_source_briefs(&self) -> io::Result<Vec<FinishedSourceBrief>> {
        let limits = self.current_limits();
        let attempts = row_limit(limits.sources.report_attempts);
        let most = row_limit(limits.briefs.records).saturating_mul(8);
        let query = Query::table(&brief_rows::TABLE)
            .filter(brief_rows::owes_a_report().and(Filter::lt("report_attempts", attempts)))
            .order(Order::asc("key"))
            .limit(most.unsigned_abs());
        let mut finished = Vec::new();
        for row in self.briefs(&query)? {
            let brief = row.brief_as_it_came();
            if !brief.source.starts_with(SOURCE_BRIEF_PREFIX) {
                continue;
            }
            let ok = row.state == BriefState::Done;
            let outcome = row
                .outcome
                .map_or_else(|| MissionOutcome::bare(ok), Serde::into_inner);
            finished.push(FinishedSourceBrief { brief, outcome, ok });
        }
        finished.sort_by_key(|entry| entry.brief.key());
        Ok(finished)
    }

    fn mark_source_reported(
        &self,
        finished: &FinishedSourceBrief,
        reported: bool,
    ) -> io::Result<()> {
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let attempts = Expr::column("report_attempts").add(Expr::value(1_i64));
            tx.records()?.update_where(
                &brief_rows::TABLE,
                &by_key(&finished.brief.key()),
                &[
                    ("report_attempts", attempts),
                    ("reported", Expr::value(reported)),
                    ("changed", Expr::value(changed)),
                ],
            )?;
            Ok(())
        })
    }
}

fn not_held() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "the Operation holds no such brief")
}

/// The brief `row` holds for `operation`.
fn held_by(row: &BriefRow, operation: &str) -> Option<HeldBrief> {
    row.held_brief()
        .filter(|held| held.operation == operation && held.brief.key() == row.key)
}

/// Clears the brief `row` keeps of `kinds`, for the content `digest`.
fn clear(
    row: &mut BriefRow,
    digest: &str,
    kinds: &[FindingKind],
    (by, at): (&str, f64),
) -> io::Result<Clearance> {
    let clearance = merge_clearance(row.clearance(), digest, kinds, by, at);
    row.clearance = Some(ClearanceRow::of(&clearance)?);
    Ok(clearance)
}

impl VettingStore for SqlRegistry {
    fn hold_brief(
        &self,
        operation: &str,
        key: &str,
        vetting: &Vetting,
        at: f64,
    ) -> io::Result<Option<HeldBrief>> {
        validate_registry_key(operation)?;
        validate_registry_key(key)?;
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let limits = self.current_limits();
            let queued = brief_in(tx, key)?.filter(|row| row.state == BriefState::New);
            let Some(mut row) = queued else {
                return Ok(None);
            };
            let held_here = tx.records()?.count(
                &brief_rows::TABLE,
                &is(BriefState::Held).and(Filter::eq("held_operation", operation)),
            )?;
            if !limits.held.per_operation.allows(held_here + 1) {
                return Err(too_many_held(operation, &limits.held));
            }
            let held = HeldBrief {
                operation: operation.to_owned(),
                brief: row.record(),
                vetting: vetting.clone(),
                held_at: at,
                eligible_at: None,
            };
            held.validate()?;
            check_held_size(&held, &limits)?;
            row.state = BriefState::Held;
            row.held = Some(HeldRow::of(&held)?);
            put(tx, row, changed)?;
            Ok(Some(held))
        })
    }

    fn held_briefs(&self, operation: &str, limit: usize) -> io::Result<Vec<HeldBrief>> {
        validate_registry_key(operation)?;
        check_limit(limit, &self.current_limits().held)?;
        let query = Query::table(&brief_rows::TABLE)
            .filter(is(BriefState::Held).and(Filter::eq("held_operation", operation)))
            .order(Order::asc("held_at"))
            .limit(limit as u64);
        Ok(self
            .briefs(&query)?
            .iter()
            .filter_map(BriefRow::held_brief)
            .filter(|held| held.validate().is_ok())
            .collect())
    }

    fn release_held(&self, operation: &str, key: &str, by: &str, at: f64) -> io::Result<Brief> {
        validate_registry_key(operation)?;
        validate_registry_key(key)?;
        check_actor(by, "", &self.current_limits().held)?;
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let mut row = brief_in(tx, key)?.ok_or_else(not_held)?;
            match row.state {
                BriefState::Held => {
                    let held = held_by(&row, operation).ok_or_else(not_held)?;
                    let kinds = held.vetting.kinds().into_iter().collect::<Vec<_>>();
                    clear(&mut row, &content_digest(&held.brief), &kinds, (by, at))?;
                    row.state = BriefState::New;
                    row.held = None;
                    put(tx, row, changed)?;
                    Ok(held.brief)
                }
                BriefState::New => {
                    let brief = row.record();
                    // Released already.
                    let cleared = row
                        .clearance()
                        .is_some_and(|clearance| !clearance.kinds_for(&brief).is_empty());
                    if cleared { Ok(brief) } else { Err(not_held()) }
                }
                _ => Err(already_decided()),
            }
        })
    }

    fn refuse_held(
        &self,
        operation: &str,
        key: &str,
        by: &str,
        reason: &str,
        at: f64,
    ) -> io::Result<Brief> {
        validate_registry_key(operation)?;
        validate_registry_key(key)?;
        check_actor(by, reason, &self.current_limits().held)?;
        self.write(|tx, changed| {
            hold_filed(tx)?;
            let row = brief_in(tx, key)?.ok_or_else(not_held)?;
            match row.state {
                BriefState::Held => {
                    let held = held_by(&row, operation).ok_or_else(not_held)?;
                    let outcome = refused_outcome(&held, by, reason, at);
                    let ending = Ending::without_transcript(&outcome, false);
                    let limits = &self.current_limits().briefs;
                    finish_row(tx, Some(row), &held.brief, &ending, changed, limits)?;
                    Ok(held.brief)
                }
                BriefState::Failed if row.ended_so(MissionOutcome::is_refused) => Ok(row.record()),
                BriefState::New => Err(not_held()),
                _ => Err(already_decided()),
            }
        })
    }

    fn settle_held(
        &self,
        operation: &str,
        key: &str,
        by: &str,
        outcome: &MissionOutcome,
    ) -> io::Result<Brief> {
        validate_registry_key(operation)?;
        validate_registry_key(key)?;
        check_actor(by, "", &self.current_limits().held)?;
        check_settled(outcome)?;
        self.write(|tx, changed| {
            hold_filed(tx)?;
            let row = brief_in(tx, key)?.ok_or_else(not_held)?;
            match row.state {
                BriefState::Held => {
                    let held = held_by(&row, operation).ok_or_else(not_held)?;
                    let ending = Ending::without_transcript(outcome, true);
                    let limits = &self.current_limits().briefs;
                    finish_row(tx, Some(row), &held.brief, &ending, changed, limits)?;
                    Ok(held.brief)
                }
                BriefState::Done if row.ended_so(MissionOutcome::is_already_implemented) => {
                    Ok(row.record())
                }
                BriefState::New => Err(not_held()),
                _ => Err(already_decided()),
            }
        })
    }

    fn withdraw_brief(
        &self,
        operation: &str,
        key: &str,
        by: &str,
        note: &str,
        at: f64,
    ) -> io::Result<Brief> {
        validate_registry_key(operation)?;
        validate_registry_key(key)?;
        check_actor(by, note, &self.current_limits().held)?;
        self.write(|tx, changed| {
            hold_filed(tx)?;
            let row = brief_in(tx, key)?.ok_or_else(not_queued)?;
            let record = row.record();
            let ours = record.operation.as_deref() == Some(operation);
            let brief = match row.state {
                BriefState::New if ours => record,
                BriefState::Held => held_by(&row, operation).ok_or_else(not_queued)?.brief,
                BriefState::Failed if ours && row.ended_so(MissionOutcome::is_withdrawn) => {
                    return Ok(record);
                }
                BriefState::New => return Err(not_queued()),
                _ => return Err(already_decided()),
            };
            let outcome = withdrawn_outcome(&brief, by, note, at);
            let ending = Ending::without_transcript(&outcome, false);
            let limits = &self.current_limits().briefs;
            finish_row(tx, Some(row), &brief, &ending, changed, limits)?;
            Ok(brief)
        })
    }

    fn requeue_held(&self, operation: &str, key: &str) -> io::Result<bool> {
        validate_registry_key(operation)?;
        validate_registry_key(key)?;
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let Some(mut row) = brief_in(tx, key)? else {
                return Ok(false);
            };
            if row.state != BriefState::Held || held_by(&row, operation).is_none() {
                return Ok(false);
            }
            row.state = BriefState::New;
            row.held = None;
            put(tx, row, changed)?;
            Ok(true)
        })
    }

    fn set_held_eligible_at(
        &self,
        operation: &str,
        key: &str,
        eligible_at: Option<f64>,
    ) -> io::Result<bool> {
        validate_registry_key(operation)?;
        validate_registry_key(key)?;
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let Some(mut row) = brief_in(tx, key)?.filter(|row| row.state == BriefState::Held)
            else {
                return Ok(false);
            };
            let Some(mut held) = held_by(&row, operation) else {
                return Ok(false);
            };
            if held.eligible_at == eligible_at {
                return Ok(true);
            }
            held.eligible_at = eligible_at;
            held.validate()?;
            check_held_size(&held, &self.current_limits())?;
            row.held = Some(HeldRow::of(&held)?);
            put(tx, row, changed)?;
            Ok(true)
        })
    }

    fn clearance(&self, key: &str) -> io::Result<Option<Clearance>> {
        validate_registry_key(key)?;
        let found = self.read_lone(|tx| brief_in(tx, key))?;
        Ok(found.and_then(|row| row.clearance()))
    }

    fn clear_brief(
        &self,
        key: &str,
        digest: &str,
        kinds: &[FindingKind],
        by: &str,
        at: f64,
    ) -> io::Result<Option<Clearance>> {
        validate_registry_key(key)?;
        check_actor(by, "", &self.current_limits().held)?;
        self.write(|tx, changed| {
            hold_briefs(tx)?;
            let mut row = brief_in(tx, key)?
                .filter(|row| row.state == BriefState::New)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "no such brief is queued")
                })?;
            if content_digest(&row.record()) != digest {
                return Ok(None);
            }
            let clearance = clear(&mut row, digest, kinds, (by, at))?;
            put(tx, row, changed)?;
            Ok(Some(clearance))
        })
    }

    fn promote_cleared(
        &self,
        operation: &str,
        proposal_id: &str,
        received_by: &str,
        kinds: &[FindingKind],
        by: &str,
        at: f64,
    ) -> io::Result<Brief> {
        validate_registry_key(operation)?;
        validate_registry_key(proposal_id)?;
        check_actor(by, "", &self.current_limits().held)?;
        self.write(|tx, changed| {
            hold_promoted(tx)?;
            let limits = &self.current_limits().briefs;
            let brief = promote_in(tx, changed, operation, proposal_id, received_by, limits)?;
            let queued = brief_in(tx, &brief.key())?.filter(|row| row.state == BriefState::New);
            if let Some(mut row) = queued {
                clear(&mut row, &content_digest(&brief), kinds, (by, at))?;
                put(tx, row, changed)?;
            }
            Ok(brief)
        })
    }
}
