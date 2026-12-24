//! Mission proposals in a table of records: one row a proposal, its brief in the columns a queued
//! brief has.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Expr, Filter, Order, Table};
use guatiao::Timestamp;
use guatiao_serde::Serde;

use super::brief_rows::{AskRow, is_unread, with_brief};
use super::db::{Row, Tx, Value};
use super::moves::{Family, GiveBack};
use super::rows::{bounded, exact, seconds, unread};
use super::to_json;
use crate::directorates::m::identity::{MissionId, RunId};
use crate::directorates::m::vetting::Vetting;
use crate::directorates::registry::limits::ProposalLimits;
use crate::directorates::registry::store::{MissionProposal, invalid_data};

/// What became of a proposal.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema,
)]
#[map(rename_all = "snake_case")]
pub(super) enum ProposalState {
    Pending,
    Approved,
    Rejected,
}

impl ProposalState {
    pub(super) const fn word(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }
}

/// A [`MissionProposal`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ProposalRow {
    operation: String,
    id: String,
    pub(super) state: ProposalState,
    parent_mission_id: String,
    proposer_agent_id: String,
    proposer_run_id: String,
    brief: AskRow,
    created_at: Timestamp,
    vetting: Option<Serde<Vetting>>,
    parent_role: Option<String>,
}

pub(super) static TABLE: LazyLock<Table<ProposalRow>> = LazyLock::new(|| {
    with_brief(
        Table::new::<ProposalRow>(FAMILY.records).key(&["operation", "id"]),
        "brief",
    )
    .index(&["operation", "state", "created_at"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_mission_proposals",
    kept: "ai6_kept_mission_proposals",
    key: &["operation", "id"],
    columns: &["state", "proposal"],
    records: "ai6_rec_mission_proposals",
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
                "ai6_kept_mission_proposals",
                &["operation", "id"],
                "proposal",
            ),
            same: |text, row| {
                old_proposal(text)
                    .and_then(|proposal| ProposalRow::of(&proposal, row.state))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let proposal = row.clone().proposal()?;
                tx.execute(
                    "INSERT INTO ai6_kept_mission_proposals \
                     (operation, id, state, proposal, created_at, revision) \
                     VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (operation, id) \
                     DO UPDATE SET state = excluded.state, proposal = excluded.proposal, \
                     created_at = excluded.created_at, revision = excluded.revision",
                    &[
                        row.operation.as_str().into(),
                        row.id.as_str().into(),
                        row.state.word().into(),
                        to_json(&proposal)?.into(),
                        proposal.created_at.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run_by(tx, 100)?;
        // The state is beside the text, which a decision leaves as it is.
        tx.execute(
            "UPDATE ai6_kept_mission_proposals SET revision = CAST($1 AS BIGINT), \
             state = (SELECT r.state FROM ai6_rec_mission_proposals r \
             WHERE r.operation = ai6_kept_mission_proposals.operation \
             AND r.id = ai6_kept_mission_proposals.id) \
             WHERE EXISTS (SELECT 1 FROM ai6_rec_mission_proposals r \
             WHERE r.operation = ai6_kept_mission_proposals.operation \
             AND r.id = ai6_kept_mission_proposals.id \
             AND r.state <> ai6_kept_mission_proposals.state)",
            &[revision.into()],
        )?;
        Ok(())
    },
};

fn old_proposal(text: &str) -> io::Result<MissionProposal> {
    serde_json::from_str(text).map_err(|error| unread("a Mission proposal", &error))
}

fn old_row(row: &Row) -> io::Result<ProposalRow> {
    let state = match row.text(2)?.as_str() {
        "pending" => ProposalState::Pending,
        "approved" => ProposalState::Approved,
        "rejected" => ProposalState::Rejected,
        _ => {
            return Err(invalid_data(
                "its state is none of pending, approved and rejected",
            ));
        }
    };
    let proposal = old_proposal(&row.text(3)?)?;
    if proposal.operation_id != row.text(0)? || proposal.id != row.text(1)? {
        return Err(invalid_data(
            "the proposal has another Operation or id than its row",
        ));
    }
    if proposal.brief.provenance.is_some() {
        return Err(invalid_data("the proposed brief has a provenance"));
    }
    ProposalRow::of(&proposal, state)
}

impl ProposalRow {
    fn of(proposal: &MissionProposal, state: ProposalState) -> io::Result<Self> {
        Ok(Self {
            operation: proposal.operation_id.clone(),
            id: proposal.id.clone(),
            state,
            parent_mission_id: proposal.parent_mission_id.to_string(),
            proposer_agent_id: proposal.proposer_agent_id.clone(),
            proposer_run_id: proposal.proposer_run_id.to_string(),
            brief: AskRow::of(&proposal.brief),
            created_at: exact(proposal.created_at)?,
            vetting: proposal.vetting.clone().map(Serde::new),
            parent_role: proposal.parent_role.clone(),
        })
    }

    /// The proposal, checked as every reader wants it.
    fn proposal(self) -> io::Result<MissionProposal> {
        let invalid = |_| invalid_data("Mission proposal record is invalid");
        let proposal = MissionProposal {
            id: self.id,
            operation_id: self.operation,
            parent_mission_id: MissionId::try_new(self.parent_mission_id).map_err(invalid)?,
            proposer_agent_id: self.proposer_agent_id,
            proposer_run_id: RunId::try_new(self.proposer_run_id).map_err(invalid)?,
            brief: self.brief.brief(),
            created_at: seconds(self.created_at),
            vetting: self.vetting.map(Serde::into_inner),
            parent_role: self.parent_role,
        };
        proposal
            .validate()
            .map_err(|error| invalid_data(error.to_string()))?;
        Ok(proposal)
    }
}

/// The proposal `id` of `operation` and what became of it.
pub(super) fn proposal_in(
    tx: &mut Tx<'_>,
    operation: &str,
    id: &str,
) -> io::Result<Option<(ProposalState, MissionProposal)>> {
    tx.records()?
        .get(&TABLE, &[operation.into(), id.into()])?
        .map(|stored| Ok((stored.row.state, stored.row.proposal()?)))
        .transpose()
}

/// Keeps `proposal`, pending, over the row it has or as a new one.
pub(super) fn put_pending(
    tx: &mut Tx<'_>,
    proposal: &MissionProposal,
    limits: &ProposalLimits,
) -> io::Result<()> {
    if !bounded(proposal, limits.record_bytes)? {
        return Err(invalid_data("Mission proposal exceeds the size limit"));
    }
    let row = ProposalRow::of(proposal, ProposalState::Pending)?;
    tx.records()?.put(&TABLE, &row)?;
    Ok(())
}

/// Decides the proposal `id` of `operation`.
pub(super) fn decide(
    tx: &mut Tx<'_>,
    operation: &str,
    id: &str,
    state: ProposalState,
) -> io::Result<()> {
    tx.records()?.update_where(
        &TABLE,
        &Filter::eq("operation", operation).and(Filter::eq("id", id)),
        &[("state", Expr::value(state.word()))],
    )?;
    Ok(())
}

fn pending(operation: &str) -> Filter {
    Filter::eq("operation", operation).and(Filter::eq("state", ProposalState::Pending.word()))
}

/// How many proposals of `operation` wait.
pub(super) fn count_pending(tx: &mut Tx<'_>, operation: &str) -> io::Result<u64> {
    Ok(tx.records()?.count(&TABLE, &pending(operation))?)
}

/// The oldest `most` proposals of `operation` that wait; `None` when one does not read.
pub(super) fn oldest_pending(
    tx: &mut Tx<'_>,
    operation: &str,
    most: usize,
) -> io::Result<Option<Vec<MissionProposal>>> {
    let order = Order::asc("created_at").then_asc("id");
    match tx
        .records()?
        .find(&TABLE, &pending(operation), &order, most)
    {
        Ok(found) => Ok(Some(
            found
                .into_iter()
                .filter_map(|stored| stored.row.proposal().ok())
                .collect(),
        )),
        Err(error) if is_unread(&error) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// As [`oldest_pending`], one by one, without those that do not read.
pub(super) fn pending_one_by_one(
    tx: &mut Tx<'_>,
    operation: &str,
    most: usize,
) -> io::Result<Vec<MissionProposal>> {
    let query = coqui_db::records::Query::table(&TABLE)
        .columns(&["id"])
        .filter(pending(operation))
        .order(Order::asc("created_at").then_asc("id"))
        .limit(most as u64);
    let ids: Vec<(String,)> = tx.records()?.select(&query)?;
    let mut read = Vec::with_capacity(ids.len());
    for (id,) in ids {
        let key: [Value; 2] = [operation.into(), id.into()];
        match tx.records()?.get(&TABLE, &key) {
            Ok(found) => read.extend(found.and_then(|stored| stored.row.proposal().ok())),
            Err(error) if is_unread(&error) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(read)
}
