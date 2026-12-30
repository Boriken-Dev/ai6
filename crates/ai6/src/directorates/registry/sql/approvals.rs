//! Green ink in two tables of records: requests with their decisions, and class authorisations.
//!
//! A request is one row from the time it is filed: `decided_*` is empty while it waits. Its times
//! are kept to the nanosecond, since an approval is a permission until one of them: rounding one
//! up would lengthen it. A write holds the tables it decides on before it reads them, and takes no
//! clock, so a gate's question waits for writers of green ink only.

use std::io;
use std::sync::LazyLock;

use coqui_db::ErrorKind;
use coqui_db::records::{Expr, Filter, Order, Query, Table};
use guatiao::schema::SchemaDoc;
use guatiao::value::visit::FromWalk;
use guatiao::{Timestamp, Value as Any};

use super::db::{Row, Tx};
use super::moves::{Family, GiveBack};
use super::rows::{bounded, end, exact, seconds, unread};
use super::runs::listed;
use super::{SqlRegistry, audit, to_json};
use crate::directorates::m::approvals::ActionScope;
use crate::directorates::m::identity::{MissionId, RunId};
use crate::directorates::registry::approvals::earlier::{Earlier, current_text};
use crate::directorates::registry::approvals::{
    Amendment, Approval, ApprovalAnswers, ApprovalForm, ApprovalLink, ApprovalMigration,
    ApprovalOption, ApprovalRequest, ApprovalStatus, ApprovalStore, Awaiting, ClassAuthorization,
    Decision, OnExpiry, Reading, Rearming, Revision, Revocation, Ruling, ThreadEntry,
    already_decided, amended, check_read, enacted, expired, expired_undecided, first_open_decision,
    match_class_approval, pending_for_amendment, rearmed, ruled, settled_expired,
    validate_expiry_ruling, validate_note, validate_rearming, validate_ruling,
};
use crate::directorates::registry::limits::ApprovalLimits;
use crate::directorates::registry::store::{AuditRecord, invalid_data, validate_registry_key};

/// An [`ApprovalRequest`] and its decision as the database keeps them.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ApprovalRow {
    operation: String,
    id: String,
    mission: String,
    /// Orders a Mission's requests as they were filed.
    seq: i64,
    run: String,
    agent: String,
    scope_kind: String,
    scope_target: String,
    reason: String,
    requested_at: Timestamp,
    expires_at: Timestamp,
    proposed_role: Option<String>,
    rearmed: Option<RearmedRow>,
    #[map(with = listed)]
    links: Vec<ApprovalLink>,
    revision: u32,
    #[map(with = listed)]
    earlier: Vec<Revision>,
    #[map(with = listed)]
    thread: Vec<ThreadEntry>,
    awaiting: Awaiting,
    #[map(with = listed)]
    options: Vec<ApprovalOption>,
    question: bool,
    title: Option<String>,
    /// The Agent's own schema.
    form: Option<Any>,
    recommended: Option<String>,
    on_expiry: OnExpiry,
    unchecked: Vec<String>,
    re_asks: u32,
    charge: bool,
    decided: Option<DecidedRow>,
}

/// A [`Rearming`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct RearmedRow {
    by: String,
    at: Timestamp,
    note: Option<String>,
    told_at: Option<Timestamp>,
}

/// What an [`Approval`] adds to its request.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct DecidedRow {
    decision: Decision,
    signer: String,
    at: Timestamp,
    expires_at: Option<Timestamp>,
    note: Option<String>,
    revoked: Option<RevokedRow>,
    notified_at: Option<Timestamp>,
    spent_at: Option<Timestamp>,
    used_at: Option<Timestamp>,
    superseded_by: Option<String>,
    option: Option<String>,
    /// What the person answered the Agent's own schema.
    answers: Option<Any>,
}

/// A [`Revocation`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct RevokedRow {
    by: String,
    at: Timestamp,
    note: Option<String>,
}

/// A [`ClassAuthorization`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ClassRow {
    operation: String,
    id: String,
    kinds: Vec<String>,
    target_pattern: String,
    agents: Vec<String>,
    roles: Vec<String>,
    clearance_min: String,
    max_uses: Option<u32>,
    uses: u32,
    expires_at: Timestamp,
    signer: String,
    created_at: Timestamp,
    revoked: Option<RevokedRow>,
    proposed_roles: Vec<String>,
}

fn is_pending() -> Filter {
    Filter::is_null("decided_decision")
}

/// The approvals of a step that nobody withdrew and no lease, gate or other Run has taken up.
fn is_unused() -> Filter {
    Filter::eq("decided_decision", ai6_diptel::word_of(&Decision::Approved))
        .and(Filter::eq("question", false))
        .and(Filter::is_null("decided_revoked_by"))
        .and(Filter::is_null("decided_spent_at"))
        .and(Filter::is_null("decided_used_at"))
        .and(Filter::is_null("decided_superseded_by"))
}

pub(super) static TABLE: LazyLock<Table<ApprovalRow>> = LazyLock::new(|| {
    Table::new::<ApprovalRow>(FAMILY.records)
        .key(&["operation", "id"])
        .flatten("rearmed")
        .flatten("decided")
        .flatten("decided_revoked")
        .index(&["mission", "operation", "seq"])
        .index(&["operation", "scope_kind"])
        .index(&["operation", "decided_decision", "decided_at"])
        .index_where(&["operation", "requested_at"], &is_pending())
        .index_where(&["operation", "decided_expires_at"], &is_unused())
});

pub(super) static CLASS_TABLE: LazyLock<Table<ClassRow>> = LazyLock::new(|| {
    Table::new::<ClassRow>(CLASSES.records)
        .key(&["operation", "id"])
        .flatten("revoked")
        .index(&["operation", "created_at"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_approvals",
    kept: "ai6_kept_approvals",
    key: &["operation", "id"],
    columns: &["mission", "state", "seq", "record"],
    records: "ai6_rec_approvals",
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
            kept: ("ai6_kept_approvals", &["operation", "id"], "record"),
            same: |text, row| {
                [true, false].into_iter().any(|decided| {
                    old_status(decided, text)
                        .and_then(|status| ApprovalRow::of(&status, row.seq))
                        .is_ok_and(|kept| kept == *row)
                })
            },
            write: &|tx, row| {
                let status = row.clone().status()?;
                let (state, record) = match &status {
                    ApprovalStatus::Pending(request) => ("pending", to_json(request)?),
                    ApprovalStatus::Decided(approval) => ("decided", to_json(approval)?),
                };
                tx.execute(
                    "INSERT INTO ai6_kept_approvals \
                     (operation, id, mission, state, record, seq, revision) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (operation, id) \
                     DO UPDATE SET mission = excluded.mission, state = excluded.state, \
                     record = excluded.record, seq = excluded.seq, revision = excluded.revision",
                    &[
                        row.operation.as_str().into(),
                        row.id.as_str().into(),
                        row.mission.as_str().into(),
                        state.into(),
                        record.into(),
                        row.seq.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)?;
        // The build before numbers a request with the clock, so the clock is past every number.
        tx.execute(
            "UPDATE ai6_clock SET revision = revision + \
             (SELECT coalesce(max(seq), 0) FROM ai6_kept_approvals) \
             WHERE name = 'registry' \
             AND revision < (SELECT coalesce(max(seq), 0) FROM ai6_kept_approvals)",
            &[],
        )?;
        Ok(())
    },
};

pub(super) const CLASSES: Family = Family {
    old: "ai6_class_authorizations",
    kept: "ai6_kept_class_authorizations",
    key: &["operation", "id"],
    columns: &["record"],
    records: "ai6_rec_class_authorizations",
    table: || &*CLASS_TABLE,
    beside: &[],
    check: |row| old_class_row(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_class_row(row)?;
        tx.records()?.insert(&CLASS_TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        GiveBack {
            table: &CLASS_TABLE,
            kept: (
                "ai6_kept_class_authorizations",
                &["operation", "id"],
                "record",
            ),
            same: |text, row| {
                old_class(text)
                    .and_then(|class| ClassRow::of(&class))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let class = ClassAuthorization::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_class_authorizations \
                     (operation, id, created_at, record, revision) VALUES ($1, $2, $3, $4, $5) \
                     ON CONFLICT (operation, id) DO UPDATE SET created_at = excluded.created_at, \
                     record = excluded.record, revision = excluded.revision",
                    &[
                        class.operation.as_str().into(),
                        class.id.as_str().into(),
                        class.created_at.into(),
                        to_json(&class)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

/// The request or decision an earlier build kept as `text`, in any shape one wrote it in.
fn old_status(decided: bool, text: &str) -> io::Result<ApprovalStatus> {
    let current = match current_text(decided, text) {
        Earlier::Rewritten(text) => Some(text),
        Earlier::Current | Earlier::Unreadable => None,
    };
    let text = current.as_deref().unwrap_or(text);
    if decided {
        serde_json::from_str(text)
            .map(ApprovalStatus::Decided)
            .map_err(|error| unread("a green ink decision", &error))
    } else {
        serde_json::from_str(text)
            .map(ApprovalStatus::Pending)
            .map_err(|error| unread("a green ink request", &error))
    }
}

fn old_row(row: &Row) -> io::Result<ApprovalRow> {
    let decided = match row.text(3)?.as_str() {
        "decided" => true,
        "pending" => false,
        _ => return Err(invalid_data("its state is neither pending nor decided")),
    };
    let status = old_status(decided, &row.text(5)?)?;
    let request = status.request();
    if request.operation != row.text(0)?
        || request.id != row.text(1)?
        || request.mission.as_str() != row.text(2)?
    {
        return Err(invalid_data(
            "the request has another Operation, id or Mission than its row",
        ));
    }
    ApprovalRow::of(&status, row.int(4)?)
}

fn old_class(text: &str) -> io::Result<ClassAuthorization> {
    serde_json::from_str(text).map_err(|error| unread("a class authorisation", &error))
}

fn old_class_row(row: &Row) -> io::Result<ClassRow> {
    let class = old_class(&row.text(2)?)?;
    if class.operation != row.text(0)? || class.id != row.text(1)? {
        return Err(invalid_data(
            "the class authorisation has another Operation or id than its row",
        ));
    }
    ClassRow::of(&class)
}

fn at(at: Option<f64>) -> io::Result<Option<Timestamp>> {
    at.map(exact).transpose()
}

impl ApprovalRow {
    fn of(status: &ApprovalStatus, seq: i64) -> io::Result<Self> {
        let request = status.request().clone();
        Ok(Self {
            operation: request.operation,
            id: request.id,
            mission: request.mission.into(),
            seq,
            run: request.run.into(),
            agent: request.agent,
            scope_kind: request.scope.kind,
            scope_target: request.scope.target,
            reason: request.reason,
            requested_at: exact(request.requested_at)?,
            expires_at: end(request.expires_at)?,
            proposed_role: request.proposed_role,
            rearmed: request
                .rearmed
                .map(|rearmed| {
                    Ok::<_, io::Error>(RearmedRow {
                        by: rearmed.by,
                        at: exact(rearmed.at)?,
                        note: rearmed.note,
                        told_at: at(rearmed.told_at)?,
                    })
                })
                .transpose()?,
            links: request.links,
            revision: request.revision,
            earlier: request.earlier,
            thread: request.thread,
            awaiting: request.awaiting,
            options: request.options,
            question: request.question,
            title: request.title,
            form: request
                .form
                .map(|form| form.schema().to_value().map_err(io::Error::other))
                .transpose()?,
            recommended: request.recommended,
            on_expiry: request.on_expiry,
            unchecked: request.unchecked,
            re_asks: request.re_asks,
            charge: request.charge,
            decided: match status {
                ApprovalStatus::Pending(_) => None,
                ApprovalStatus::Decided(approval) => Some(DecidedRow::of(approval)?),
            },
        })
    }

    /// The request, or its decision. Fails for a row that holds what no request can.
    fn status(self) -> io::Result<ApprovalStatus> {
        let invalid = |what: &str| invalid_data(format!("invalid green ink record: {what}"));
        let request = ApprovalRequest {
            id: self.id,
            operation: self.operation,
            mission: MissionId::try_new(self.mission).map_err(|_| invalid("its Mission"))?,
            run: RunId::try_new(self.run).map_err(|_| invalid("its Run"))?,
            agent: self.agent,
            scope: ActionScope {
                kind: self.scope_kind,
                target: self.scope_target,
            },
            reason: self.reason,
            requested_at: seconds(self.requested_at),
            expires_at: seconds(self.expires_at),
            proposed_role: self.proposed_role,
            rearmed: self.rearmed.map(|rearmed| Rearming {
                by: rearmed.by,
                at: seconds(rearmed.at),
                note: rearmed.note,
                told_at: rearmed.told_at.map(seconds),
            }),
            links: self.links,
            revision: self.revision,
            earlier: self.earlier,
            thread: self.thread,
            awaiting: self.awaiting,
            options: self.options,
            question: self.question,
            title: self.title,
            form: self
                .form
                .map(|form| SchemaDoc::from_value(&form).map(ApprovalForm::from))
                .transpose()
                .map_err(|_| invalid("its form"))?,
            recommended: self.recommended,
            on_expiry: self.on_expiry,
            unchecked: self.unchecked,
            re_asks: self.re_asks,
            charge: self.charge,
        };
        let Some(decided) = self.decided else {
            return Ok(ApprovalStatus::Pending(request));
        };
        Ok(ApprovalStatus::Decided(Approval {
            request,
            decision: decided.decision,
            signer: decided.signer,
            at: seconds(decided.at),
            expires_at: decided.expires_at.map(seconds),
            note: decided.note,
            revoked: decided.revoked.map(Into::into),
            notified_at: decided.notified_at.map(seconds),
            spent_at: decided.spent_at.map(seconds),
            used_at: decided.used_at.map(seconds),
            superseded_by: decided.superseded_by,
            option: decided.option,
            answers: decided
                .answers
                .map(|answers| ApprovalAnswers::of(answers).ok_or_else(|| invalid("its answers")))
                .transpose()?,
        }))
    }
}

impl DecidedRow {
    fn of(approval: &Approval) -> io::Result<Self> {
        Ok(Self {
            decision: approval.decision,
            signer: approval.signer.clone(),
            // A request nobody decided is decided at its expiry.
            at: end(approval.at)?,
            expires_at: approval.expires_at.map(end).transpose()?,
            note: approval.note.clone(),
            revoked: approval.revoked.as_ref().map(RevokedRow::of).transpose()?,
            notified_at: at(approval.notified_at)?,
            spent_at: at(approval.spent_at)?,
            used_at: at(approval.used_at)?,
            superseded_by: approval.superseded_by.clone(),
            option: approval.option.clone(),
            answers: approval
                .answers
                .as_ref()
                .map(|answers| answers.as_map().clone().into()),
        })
    }
}

impl RevokedRow {
    fn of(revoked: &Revocation) -> io::Result<Self> {
        Ok(Self {
            by: revoked.by.clone(),
            at: exact(revoked.at)?,
            note: revoked.note.clone(),
        })
    }
}

impl From<RevokedRow> for Revocation {
    fn from(row: RevokedRow) -> Self {
        Self::new(row.by, seconds(row.at), row.note)
    }
}

impl ClassRow {
    fn of(class: &ClassAuthorization) -> io::Result<Self> {
        let revoked = class.revoked.as_ref().map(RevokedRow::of).transpose()?;
        let class = class.clone();
        Ok(Self {
            operation: class.operation,
            id: class.id,
            kinds: class.kinds,
            target_pattern: class.target_pattern,
            agents: class.agents,
            roles: class.roles,
            clearance_min: class.clearance_min,
            max_uses: class.max_uses,
            uses: class.uses,
            expires_at: end(class.expires_at)?,
            signer: class.signer,
            created_at: exact(class.created_at)?,
            revoked,
            proposed_roles: class.proposed_roles,
        })
    }
}

impl From<ClassRow> for ClassAuthorization {
    fn from(row: ClassRow) -> Self {
        Self {
            id: row.id,
            operation: row.operation,
            kinds: row.kinds,
            target_pattern: row.target_pattern,
            agents: row.agents,
            roles: row.roles,
            clearance_min: row.clearance_min,
            max_uses: row.max_uses,
            uses: row.uses,
            expires_at: seconds(row.expires_at),
            signer: row.signer,
            created_at: seconds(row.created_at),
            revoked: row.revoked.map(Into::into),
            proposed_roles: row.proposed_roles,
        }
    }
}

/// `at`, in Unix seconds, to compare the times of green ink with: one before the years kept is
/// their first instant.
fn bound(at: f64) -> io::Result<Timestamp> {
    const FIRST: i64 = -62_167_219_200;
    #[expect(clippy::cast_precision_loss, reason = "exact: 36 bits")]
    let first = FIRST as f64;
    if at == f64::INFINITY {
        return end(f64::MAX);
    }
    // Not `max`, which would make a number of what is none.
    end(if at < first { first } else { at })
}

/// A request or decision and the number that orders it.
type Kept = (i64, ApprovalStatus);

/// Whether a request that waits has expired at `now`; `now` of zero never expires one.
fn is_due(status: &ApprovalStatus, now: f64) -> bool {
    matches!(status, ApprovalStatus::Pending(request) if now > 0.0 && request.expires_at <= now)
}

fn hold(tx: &mut Tx<'_>) -> io::Result<()> {
    Ok(tx.records()?.hold(&[&*TABLE])?)
}

/// Whether `error` says a row did not read, as against the database failing.
fn is_unread(error: &coqui_db::Error) -> bool {
    error.kind() == ErrorKind::InvalidData && error.row_key().is_some()
}

/// The rows of `table` that `filter` answers, in `order`, and the ids of those that do not read,
/// one by one: what is left to do when a read of them together met one.
fn one_by_one<T: FromWalk>(
    tx: &mut Tx<'_>,
    table: &Table<T>,
    filter: &Filter,
    order: &Order,
) -> io::Result<(Vec<T>, Vec<String>)> {
    let records = tx.records()?;
    let keys: Vec<(String, String)> = records.select(
        &Query::table(table)
            .filter(filter.clone())
            .order(order.clone()),
    )?;
    let (mut rows, mut unreadable) = (Vec::new(), Vec::new());
    for (operation, id) in keys {
        match records.get(table, &[operation.into(), id.as_str().into()]) {
            Ok(found) => rows.extend(found.map(|stored| stored.row)),
            Err(error) if is_unread(&error) => unreadable.push(id),
            Err(error) => return Err(error.into()),
        }
    }
    Ok((rows, unreadable))
}

/// The requests of `rows`, the ones that hold what no request can among the unreadable.
fn reading_of((rows, mut unreadable): (Vec<ApprovalRow>, Vec<String>)) -> Reading<Kept> {
    let mut read = Vec::with_capacity(rows.len());
    for row in rows {
        let (seq, id) = (row.seq, row.id.clone());
        match row.status() {
            Ok(status) => read.push((seq, status)),
            Err(_) => unreadable.push(id),
        }
    }
    Reading {
        rows: read,
        unreadable,
    }
}

/// The requests `filter` answers, in `order`, as they are kept, naming those that do not read.
fn kept_in(tx: &mut Tx<'_>, filter: &Filter, order: &Order) -> io::Result<Reading<Kept>> {
    match tx.records()?.find(&TABLE, filter, order, usize::MAX) {
        Ok(found) => Ok(reading_of((
            found.into_iter().map(|stored| stored.row).collect(),
            Vec::new(),
        ))),
        Err(error) if is_unread(&error) => one_by_one(tx, &TABLE, filter, order).map(reading_of),
        Err(error) => Err(error.into()),
    }
}

/// As [`kept_in`], the requests that expired by `now` decided so. The caller holds the table.
fn settled_in(
    tx: &mut Tx<'_>,
    filter: &Filter,
    order: &Order,
    now: f64,
    limits: &ApprovalLimits,
) -> io::Result<Reading<Kept>> {
    let mut reading = kept_in(tx, filter, order)?;
    for (seq, status) in &mut reading.rows {
        if is_due(status, now) {
            let approval = expired(status.request());
            settle(tx, *seq, &approval, limits)?;
            *status = ApprovalStatus::Decided(approval);
        }
    }
    Ok(reading)
}

/// The request of this key as it is kept.
fn get(tx: &mut Tx<'_>, operation: &str, id: &str) -> io::Result<Option<Kept>> {
    tx.records()?
        .get(&TABLE, &[operation.into(), id.into()])?
        .map(|stored| Ok((stored.row.seq, stored.row.status()?)))
        .transpose()
}

/// The request and its decision, expiring a pending request at `now`. The caller holds the table.
fn status_in(
    tx: &mut Tx<'_>,
    operation: &str,
    id: &str,
    now: f64,
    limits: &ApprovalLimits,
) -> io::Result<Option<Kept>> {
    let Some((seq, status)) = get(tx, operation, id)? else {
        return Ok(None);
    };
    if is_due(&status, now) {
        let approval = expired(status.request());
        settle(tx, seq, &approval, limits)?;
        return Ok(Some((seq, ApprovalStatus::Decided(approval))));
    }
    Ok(Some((seq, status)))
}

/// Refuses a record longer than its limit, counted as the JSON the file Registry writes.
fn check_size(record: &impl serde::Serialize, limits: &ApprovalLimits) -> io::Result<()> {
    if bounded(record, limits.record_bytes)? {
        Ok(())
    } else {
        Err(invalid_data("green ink record exceeds the size limit"))
    }
}

/// Stores a decision over its request.
fn settle(
    tx: &mut Tx<'_>,
    seq: i64,
    approval: &Approval,
    limits: &ApprovalLimits,
) -> io::Result<()> {
    check_size(approval, limits)?;
    let row = ApprovalRow::of(&ApprovalStatus::Decided(approval.clone()), seq)?;
    tx.records()?.put(&TABLE, &row)?;
    Ok(())
}

/// Stores `request`, pending, over the row it has.
fn put_pending(
    tx: &mut Tx<'_>,
    seq: i64,
    request: &ApprovalRequest,
    limits: &ApprovalLimits,
) -> io::Result<()> {
    check_size(request, limits)?;
    let row = ApprovalRow::of(&ApprovalStatus::Pending(request.clone()), seq)?;
    tx.records()?.put(&TABLE, &row)?;
    Ok(())
}

/// The requests of one Mission, and the order they were filed in.
fn of_mission(operation: &str, mission: &str) -> (Filter, Order) {
    (
        Filter::eq("mission", mission).and(Filter::eq("operation", operation)),
        Order::asc("seq").then_asc("id"),
    )
}

/// Adds a request or its decision after the Mission's others, counting it against its bound.
fn insert(tx: &mut Tx<'_>, status: &ApprovalStatus, limits: &ApprovalLimits) -> io::Result<()> {
    let request = status.request();
    let (own, _) = of_mission(&request.operation, request.mission.as_str());
    let found: Vec<(i64, Option<i64>)> =
        tx.records()?
            .select(&Query::table(&TABLE).filter(own).select([
                Expr::count().named("made"),
                Expr::max(Expr::column("seq")).named("last"),
            ]))?;
    let (made, last) = found.first().copied().unwrap_or_default();
    let most = limits.mission_requests;
    if !most.allows(made + 1) {
        return Err(invalid_data(format!(
            "the Mission has made {most} green ink requests"
        )));
    }
    match status {
        ApprovalStatus::Pending(request) => check_size(request, limits)?,
        ApprovalStatus::Decided(approval) => check_size(approval, limits)?,
    }
    let row = ApprovalRow::of(status, last.unwrap_or(0) + 1)?;
    tx.records()?.insert(&TABLE, &row)?;
    Ok(())
}

/// Refuses one more pending request than an Operation may have.
fn check_waiting(tx: &mut Tx<'_>, operation: &str, limits: &ApprovalLimits) -> io::Result<()> {
    let pending = tx.records()?.count(
        &TABLE,
        &Filter::eq("operation", operation).and(is_pending()),
    )?;
    let most = limits.pending;
    if most.allows(pending + 1) {
        Ok(())
    } else {
        Err(invalid_data(format!(
            "the Operation has {most} requests waiting for green ink"
        )))
    }
}

fn decided_in(tx: &mut Tx<'_>, operation: &str, id: &str) -> io::Result<(i64, Approval)> {
    match get(tx, operation, id)? {
        Some((seq, ApprovalStatus::Decided(approval))) => Ok((seq, approval)),
        _ => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no decided green ink request",
        )),
    }
}

/// The Operation's class authorisations `more` answers too, as they were granted. One that does
/// not read approves nothing and is left out.
fn classes_in(
    tx: &mut Tx<'_>,
    operation: &str,
    more: Filter,
) -> io::Result<Vec<ClassAuthorization>> {
    let filter = Filter::eq("operation", operation).and(more);
    let order = Order::asc("created_at").then_asc("id");
    let rows: Vec<ClassRow> = match tx
        .records()?
        .find(&CLASS_TABLE, &filter, &order, usize::MAX)
    {
        Ok(found) => found.into_iter().map(|stored| stored.row).collect(),
        Err(error) if is_unread(&error) => one_by_one(tx, &CLASS_TABLE, &filter, &order)?.0,
        Err(error) => return Err(error.into()),
    };
    Ok(rows.into_iter().map(Into::into).collect())
}

fn put_class(
    tx: &mut Tx<'_>,
    class: &ClassAuthorization,
    limits: &ApprovalLimits,
) -> io::Result<()> {
    check_size(class, limits)?;
    tx.records()?.put(&CLASS_TABLE, &ClassRow::of(class)?)?;
    Ok(())
}

impl SqlRegistry {
    /// Changes green ink: `work` runs once the earlier writers of requests are done.
    fn write_approvals<T>(
        &self,
        work: impl FnOnce(&mut Tx<'_>, &ApprovalLimits) -> io::Result<T>,
    ) -> io::Result<T> {
        self.write_approvals_said(false, work)
    }

    /// [`write_approvals`](Self::write_approvals), of work that also writes its own entry to the
    /// audit log when it is `said`.
    fn write_approvals_said<T>(
        &self,
        said: bool,
        work: impl FnOnce(&mut Tx<'_>, &ApprovalLimits) -> io::Result<T>,
    ) -> io::Result<T> {
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            if said {
                tx.records()?.hold(&[&*TABLE, &*audit::TABLE])?;
            } else {
                hold(tx)?;
            }
            work(tx, &limits.approvals)
        })
    }

    /// Changes the decision of this key.
    fn change_decided<T>(
        &self,
        operation: &str,
        id: &str,
        change: impl FnOnce(&mut Approval) -> io::Result<(bool, T)>,
    ) -> io::Result<T> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        self.write_approvals(|tx, limits| {
            let (seq, mut approval) = decided_in(tx, operation, id)?;
            let (changed, answer) = change(&mut approval)?;
            if changed {
                settle(tx, seq, &approval, limits)?;
            }
            Ok(answer)
        })
    }

    /// The first `most` requests `filter` answers, in `order`, as they are kept, naming those that
    /// do not read; all of them when one does not.
    fn first_approvals(
        &self,
        filter: &Filter,
        order: &Order,
        most: usize,
    ) -> io::Result<Reading<Kept>> {
        let found = self.read_lone(|tx| -> io::Result<_> {
            match tx.records()?.find(&TABLE, filter, order, most) {
                Ok(found) => Ok(Some(found)),
                Err(error) if is_unread(&error) => Ok(None),
                Err(error) => Err(error.into()),
            }
        })?;
        match found {
            Some(found) => Ok(reading_of((
                found.into_iter().map(|stored| stored.row).collect(),
                Vec::new(),
            ))),
            None => self
                .read(|tx| one_by_one(tx, &TABLE, filter, order))
                .map(reading_of),
        }
    }

    /// As [`first_approvals`](Self::first_approvals), without a bound.
    fn kept_approvals(&self, filter: &Filter, order: &Order) -> io::Result<Reading<Kept>> {
        self.first_approvals(filter, order, usize::MAX)
    }

    /// As [`kept_approvals`](Self::kept_approvals), the requests that expired by `now` decided so:
    /// a read alone unless there is one to decide.
    fn settled_approvals(
        &self,
        filter: &Filter,
        order: &Order,
        now: f64,
    ) -> io::Result<Reading<ApprovalStatus>> {
        let mut reading = self.kept_approvals(filter, order)?;
        if reading.rows.iter().any(|(_, status)| is_due(status, now)) {
            reading =
                self.write_approvals(|tx, limits| settled_in(tx, filter, order, now, limits))?;
        }
        Ok(statuses(reading))
    }

    /// The decisions of `decision` made since, the newest first, no more than one listing holds.
    fn decided_since(
        &self,
        operation: &str,
        decision: Decision,
        since: f64,
    ) -> io::Result<Reading<Approval>> {
        validate_registry_key(operation)?;
        let filter = Filter::eq("operation", operation)
            .and(Filter::eq(
                "decided_decision",
                ai6_diptel::word_of(&decision),
            ))
            .and(Filter::ge("decided_at", bound(since)?));
        let order = Order::desc("decided_at").then_asc("id");
        let most = self.current_limits().approvals.expired_listed.or_max();
        let mut reading = decided(self.first_approvals(&filter, &order, most)?);
        reading.rows.truncate(most);
        Ok(reading)
    }

    /// The Operation's unused approvals that `ends` answers too, in `order`.
    fn unused(&self, operation: &str, ends: Filter, order: &Order) -> io::Result<Vec<Approval>> {
        validate_registry_key(operation)?;
        let filter = Filter::eq("operation", operation)
            .and(is_unused())
            .and(ends);
        Ok(decided(self.kept_approvals(&filter, order)?).rows)
    }

    /// Removes the requests of `mission`, with their copies in the table the move kept, and answers
    /// how many there were. The caller holds the table.
    pub(super) fn remove_mission_approvals(
        &self,
        tx: &mut Tx<'_>,
        mission: &str,
    ) -> io::Result<u64> {
        if self.db.keeps(FAMILY.kept) {
            tx.execute(
                "DELETE FROM ai6_kept_approvals WHERE mission = $1",
                &[mission.into()],
            )?;
        }
        Ok(tx
            .records()?
            .delete_where(&TABLE, &Filter::eq("mission", mission))?)
    }

    /// Spoils the stored links of a request or decision, as a bad write would leave them.
    #[cfg(test)]
    pub(crate) fn corrupt_approval(&self, _state: &str, operation: &str, id: &str, record: &str) {
        self.write(|tx, _| {
            tx.execute(
                "UPDATE ai6_rec_approvals SET links = $1 WHERE operation = $2 AND id = $3",
                &[
                    super::db::Value::Bytes(record.as_bytes().to_vec()),
                    operation.into(),
                    id.into(),
                ],
            )
            .map(drop)
        })
        .unwrap();
    }
}

fn statuses(reading: Reading<Kept>) -> Reading<ApprovalStatus> {
    Reading {
        rows: reading.rows.into_iter().map(|(_, status)| status).collect(),
        unreadable: reading.unreadable,
    }
}

/// The decisions among what was read.
fn decided(reading: Reading<Kept>) -> Reading<Approval> {
    Reading {
        rows: reading
            .rows
            .into_iter()
            .filter_map(|(_, status)| match status {
                ApprovalStatus::Decided(approval) => Some(approval),
                ApprovalStatus::Pending(_) => None,
            })
            .collect(),
        unreadable: reading.unreadable,
    }
}

impl ApprovalStore for SqlRegistry {
    /// Nothing: a record of an earlier shape is rewritten as it moves into this build's tables.
    fn migrate_approvals(&self) -> io::Result<ApprovalMigration> {
        Ok(ApprovalMigration::default())
    }

    fn check_approvals(&self) -> io::Result<ApprovalMigration> {
        let reading = self.kept_approvals(&Filter::all(), &Order::by_key())?;
        Ok(ApprovalMigration {
            rewritten: 0,
            unreadable: reading.unreadable,
        })
    }

    fn file_approval(
        &self,
        request: &ApprovalRequest,
        coalesce_incident: bool,
    ) -> io::Result<(ApprovalStatus, bool)> {
        request.validate(&self.current_limits().approvals)?;
        self.write_approvals(|tx, limits| {
            if let Some((_, status)) = get(tx, &request.operation, &request.id)? {
                return Ok((status, false));
            }
            if coalesce_incident && !request.question {
                let (own, order) = of_mission(&request.operation, request.mission.as_str());
                let reading = settled_in(tx, &own, &order, request.requested_at, limits)?;
                let statuses = whole(statuses(reading))?;
                if let Some(first) = first_open_decision(&statuses, false) {
                    return Ok((ApprovalStatus::Pending(first.clone()), false));
                }
            }
            check_waiting(tx, &request.operation, limits)?;
            let status = ApprovalStatus::Pending(request.clone());
            insert(tx, &status, limits)?;
            Ok((status, true))
        })
    }

    fn approval(&self, operation: &str, id: &str, now: f64) -> io::Result<Option<ApprovalStatus>> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let mut found = self.read_lone(|tx| get(tx, operation, id))?;
        if found
            .as_ref()
            .is_some_and(|(_, status)| is_due(status, now))
        {
            found = self.write_approvals(|tx, limits| status_in(tx, operation, id, now, limits))?;
        }
        Ok(found.map(|(_, status)| status))
    }

    fn step_requests(&self, operation: &str, kind: &str) -> io::Result<Vec<ApprovalStatus>> {
        validate_registry_key(operation)?;
        let filter = Filter::eq("operation", operation).and(Filter::eq("scope_kind", kind));
        Ok(statuses(self.kept_approvals(&filter, &Order::by_key())?).rows)
    }

    fn pending_approvals(&self, operation: &str, now: f64) -> io::Result<Vec<ApprovalRequest>> {
        Ok(self.pending_approvals_reading(operation, now)?.rows)
    }

    fn pending_approvals_reading(
        &self,
        operation: &str,
        now: f64,
    ) -> io::Result<Reading<ApprovalRequest>> {
        validate_registry_key(operation)?;
        let reading = self.settled_approvals(
            &Filter::eq("operation", operation).and(is_pending()),
            &Order::asc("requested_at").then_asc("id"),
            now,
        )?;
        Ok(Reading {
            rows: reading
                .rows
                .into_iter()
                .filter_map(|status| match status {
                    ApprovalStatus::Pending(request) => Some(request),
                    ApprovalStatus::Decided(_) => None,
                })
                .collect(),
            unreadable: reading.unreadable,
        })
    }

    fn mission_approvals(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Vec<ApprovalStatus>> {
        whole(self.mission_approvals_reading(operation, mission, now)?)
    }

    fn mission_approvals_reading(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Reading<ApprovalStatus>> {
        validate_registry_key(operation)?;
        validate_registry_key(mission)?;
        let (own, order) = of_mission(operation, mission);
        self.settled_approvals(&own, &order, now)
    }

    fn live_approval(
        &self,
        operation: &str,
        mission: &str,
        scope: &ActionScope,
        now: f64,
    ) -> io::Result<Option<Approval>> {
        Ok(self
            .mission_approvals(operation, mission, now)?
            .into_iter()
            .find_map(|status| match status {
                ApprovalStatus::Decided(approval)
                    if !approval.request.question
                        && approval.request.scope.covers(scope)
                        && approval.is_live(now) =>
                {
                    Some(approval)
                }
                _ => None,
            }))
    }

    fn decide_approval(&self, operation: &str, id: &str, ruling: &Ruling) -> io::Result<Approval> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        validate_ruling(ruling, &self.current_limits().approvals)?;
        // A request found expired is recorded as expired even though the ruling is refused,
        // so the transaction commits and the refusal is returned after it.
        self.write_approvals(|tx, limits| {
            Ok(match status_in(tx, operation, id, ruling.at, limits)? {
                None => Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "no such green ink request",
                )),
                Some((_, ApprovalStatus::Decided(approval)))
                    if approval.decision == ruling.decision
                        && approval.signer == ruling.signer
                        && approval.request.revision == ruling.revision
                        && (ruling.option.is_none() || approval.option == ruling.option) =>
                {
                    Ok(approval)
                }
                Some((_, ApprovalStatus::Decided(approval))) => {
                    Err(already_decided(&approval, ruling.revision))
                }
                Some((seq, ApprovalStatus::Pending(request))) => {
                    // The same transaction as the write, after the lock every writer takes.
                    check_read(&request, ruling.revision)?;
                    let approval = ruled(request, ruling)?;
                    settle(tx, seq, &approval, limits)?;
                    Ok(approval)
                }
            })
        })?
    }

    fn revoke_approval(
        &self,
        operation: &str,
        id: &str,
        revocation: &Revocation,
    ) -> io::Result<Approval> {
        validate_note(revocation.note.as_deref(), &self.current_limits().approvals)?;
        self.change_decided(operation, id, |approval| {
            if approval.decision != Decision::Approved {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "only an approval can be revoked",
                ));
            }
            let changed = approval.revoked.is_none();
            if changed {
                approval.revoked = Some(revocation.clone());
            }
            Ok((changed, approval.clone()))
        })
    }

    fn expired_approvals(
        &self,
        operation: &str,
        since: f64,
        now: f64,
    ) -> io::Result<Vec<Approval>> {
        Ok(self.expired_approvals_reading(operation, since, now)?.rows)
    }

    fn expired_approvals_reading(
        &self,
        operation: &str,
        since: f64,
        now: f64,
    ) -> io::Result<Reading<Approval>> {
        self.pending_approvals(operation, now)?;
        self.decided_since(operation, Decision::Expired, since)
    }

    fn rejected_approvals(&self, operation: &str, since: f64) -> io::Result<Vec<Approval>> {
        Ok(self.rejected_approvals_reading(operation, since)?.rows)
    }

    fn rejected_approvals_reading(
        &self,
        operation: &str,
        since: f64,
    ) -> io::Result<Reading<Approval>> {
        self.decided_since(operation, Decision::Rejected, since)
    }

    fn rearm_approval_said(
        &self,
        operation: &str,
        id: &str,
        rearming: &Rearming,
        expires_at: f64,
        said: Option<&AuditRecord>,
    ) -> io::Result<ApprovalRequest> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        validate_rearming(rearming, expires_at, &self.current_limits().approvals)?;
        let said = said.map(|said| self.audit_row(said)).transpose()?;
        self.write_approvals_said(said.is_some(), |tx, limits| {
            let (seq, status) = status_in(tx, operation, id, rearming.at, limits)?.unzip();
            let approval = expired_undecided(status, &rearming.by)?;
            check_waiting(tx, operation, limits)?;
            let request = rearmed(approval.request, rearming, expires_at);
            if let Some(said) = &said {
                audit::say(tx, said)?;
            }
            put_pending(tx, seq.unwrap_or_default(), &request, limits)?;
            Ok(request)
        })
    }

    fn enact_expired_approval(
        &self,
        operation: &str,
        id: &str,
        at: f64,
        expires_at: f64,
        said: &AuditRecord,
    ) -> io::Result<Approval> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let said = self.audit_row(said)?;
        // A request found expired is recorded as expired even though enacting it is refused.
        self.write_approvals_said(true, |tx, limits| {
            Ok(match status_in(tx, operation, id, at, limits)? {
                None => Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "no such green ink request",
                )),
                Some((_, ApprovalStatus::Pending(_))) => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "the request is still waiting",
                )),
                Some((seq, ApprovalStatus::Decided(approval))) => {
                    enacted(approval.clone(), at, expires_at).and_then(|enacted| {
                        if enacted != approval {
                            audit::say(tx, &said)?;
                            settle(tx, seq, &enacted, limits)?;
                        }
                        Ok(enacted)
                    })
                }
            })
        })?
    }

    fn settle_expired_approval(
        &self,
        operation: &str,
        id: &str,
        ruling: &Ruling,
        said: &AuditRecord,
    ) -> io::Result<Option<Approval>> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        validate_expiry_ruling(ruling, &self.current_limits().approvals)?;
        let said = self.audit_row(said)?;
        self.write_approvals_said(true, |tx, limits| {
            let (seq, status) = status_in(tx, operation, id, ruling.at, limits)?.unzip();
            let settled = settled_expired(status, ruling)?;
            if let Some(approval) = &settled {
                audit::say(tx, &said)?;
                settle(tx, seq.unwrap_or_default(), approval, limits)?;
            }
            Ok(settled)
        })
    }

    fn amend_approval(
        &self,
        operation: &str,
        id: &str,
        amendment: &Amendment,
        now: f64,
    ) -> io::Result<ApprovalRequest> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        // A request found expired is recorded as expired even though the change is refused, so
        // the transaction commits and the refusal is returned after it.
        self.write_approvals(|tx, limits| {
            let (seq, status) = status_in(tx, operation, id, now, limits)?.unzip();
            Ok(pending_for_amendment(status).and_then(|request| {
                let request = amended(request, amendment, limits)?;
                put_pending(tx, seq.unwrap_or_default(), &request, limits)?;
                Ok(request)
            }))
        })?
    }

    fn mark_rearming_told(&self, operation: &str, id: &str, at: f64) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        self.write_approvals(|tx, limits| {
            let Some((seq, ApprovalStatus::Pending(mut request))) = get(tx, operation, id)? else {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "no pending green ink request",
                ));
            };
            if let Some(rearming) = request.rearmed.as_mut().filter(|r| r.told_at.is_none()) {
                rearming.told_at = Some(at);
                put_pending(tx, seq, &request, limits)?;
            }
            Ok(())
        })
    }

    fn spend_approval(&self, operation: &str, id: &str, at: f64) -> io::Result<bool> {
        self.change_decided(operation, id, |approval| {
            let spends = approval.spent_at.is_none() && approval.is_live(at);
            if spends {
                approval.spent_at = Some(at);
            }
            Ok((spends, spends))
        })
    }

    fn mark_approval_notified(&self, operation: &str, id: &str, at: f64) -> io::Result<()> {
        self.change_decided(operation, id, |approval| {
            let first = approval.notified_at.is_none();
            approval.notified_at.get_or_insert(at);
            Ok((first, ()))
        })
    }

    fn mark_approval_used(&self, operation: &str, id: &str, at: f64) -> io::Result<()> {
        self.change_decided(operation, id, |approval| {
            let first = approval.used_at.is_none();
            approval.used_at.get_or_insert(at);
            Ok((first, ()))
        })
    }

    fn supersede_approval(&self, operation: &str, id: &str, run: &str) -> io::Result<()> {
        self.change_decided(operation, id, |approval| {
            let first = approval.superseded_by.is_none();
            approval.superseded_by.get_or_insert_with(|| run.to_owned());
            Ok((first, ()))
        })
    }

    fn lapsed_approvals(&self, operation: &str, since: f64, now: f64) -> io::Result<Vec<Approval>> {
        self.unused(
            operation,
            Filter::gt("decided_expires_at", bound(since)?)
                .and(Filter::le("decided_expires_at", bound(now)?)),
            &Order::asc("decided_expires_at").then_asc("id"),
        )
    }

    fn unused_approvals(&self, operation: &str, now: f64) -> io::Result<Vec<Approval>> {
        self.unused(
            operation,
            Filter::gt("decided_expires_at", bound(now)?),
            &Order::asc("decided_at").then_asc("id"),
        )
    }

    fn approve_by_class(
        &self,
        request: &ApprovalRequest,
        role: Option<&str>,
        clearance: &str,
        now: f64,
    ) -> io::Result<Option<Approval>> {
        let limits = self.current_limits();
        let limits = &limits.approvals;
        request.validate(limits)?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE, &*CLASS_TABLE])?;
            if get(tx, &request.operation, &request.id)?.is_some() {
                return Ok(None);
            }
            let standing = Filter::is_null("revoked_by").and(Filter::gt("expires_at", bound(now)?));
            let classes = classes_in(tx, &request.operation, standing)?;
            let Some((class, approval)) =
                match_class_approval(classes, request, role, clearance, now)
            else {
                return Ok(None);
            };
            put_class(tx, &class, limits)?;
            insert(tx, &ApprovalStatus::Decided(approval.clone()), limits)?;
            Ok(Some(approval))
        })
    }

    fn put_class_authorization(&self, record: &ClassAuthorization) -> io::Result<()> {
        let limits = self.current_limits();
        let limits = &limits.approvals;
        record.validate(limits)?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*CLASS_TABLE])?;
            let own = Filter::eq("operation", record.operation.as_str());
            let taken = own.clone().and(Filter::eq("id", record.id.as_str()));
            if records.exists(&Query::table(&CLASS_TABLE).filter(taken))? {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "the class authorisation identity is taken",
                ));
            }
            let most = limits.class_authorizations;
            if !most.allows(records.count(&CLASS_TABLE, &own)? + 1) {
                return Err(invalid_data(format!(
                    "the Operation holds {most} class authorisations"
                )));
            }
            put_class(tx, record, limits)
        })
    }

    fn class_authorizations(&self, operation: &str) -> io::Result<Vec<ClassAuthorization>> {
        validate_registry_key(operation)?;
        self.read(|tx| classes_in(tx, operation, Filter::all()))
    }

    fn revoke_class_authorization(
        &self,
        operation: &str,
        id: &str,
        by: &str,
        at: f64,
    ) -> io::Result<ClassAuthorization> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*CLASS_TABLE])?;
            let found = records
                .get(&CLASS_TABLE, &[operation.into(), id.into()])?
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "no such class authorisation")
                })?;
            let mut record = ClassAuthorization::from(found.row);
            if record.revoked.is_none() {
                record.revoked = Some(Revocation::new(by, at, None));
                put_class(tx, &record, &limits.approvals)?;
            }
            Ok(record)
        })
    }
}

/// What was read, refusing when a row did not: a decision on a Mission's approvals must not pass
/// over one it cannot read.
fn whole(reading: Reading<ApprovalStatus>) -> io::Result<Vec<ApprovalStatus>> {
    match reading.notice() {
        Some(notice) => Err(invalid_data(format!("green ink: {notice}"))),
        None => Ok(reading.rows),
    }
}
