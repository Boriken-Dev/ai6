//! Green ink requests, decisions and class authorisations in `ai6_approvals` and
//! `ai6_class_authorizations`.

use std::io;

use super::db::Tx;
use super::{SqlRegistry, bounded_json, from_json};
use crate::directorates::m::approvals::ActionScope;
use crate::directorates::registry::approvals::earlier::{Earlier, current_text};
use crate::directorates::registry::approvals::{
    Amendment, Approval, ApprovalMigration, ApprovalRequest, ApprovalStatus, ApprovalStore,
    ClassAuthorization, Decision, Reading, Rearming, Revocation, Ruling, amended, enacted, expired,
    expired_undecided, first_open_decision, match_class_approval, never_used, newest_expired,
    newest_rejected, pending_for_amendment, rearmed, ruled, still_unused, validate_note,
    validate_rearming, validate_ruling,
};
use crate::directorates::registry::limits::ApprovalLimits;
use crate::directorates::registry::store::{invalid_data, validate_registry_key};

fn record_json(value: &impl serde::Serialize, limits: &ApprovalLimits) -> io::Result<String> {
    bounded_json(value, limits.record_bytes, "green ink record")
}

/// What [`earlier_rows`] found: the rows to rewrite, as Operation and ID, and the IDs of the rows
/// that do not read even so.
type EarlierRows = (Vec<(String, String)>, Vec<String>);

/// The rows an earlier build wrote in a shape this one does not read, and the rows that do not
/// decode and are not one of those.
fn earlier_rows(tx: &mut Tx<'_>) -> io::Result<EarlierRows> {
    let (mut stale, mut unreadable) = (Vec::new(), Vec::new());
    for row in tx.query(
        "SELECT operation, id, state, record FROM ai6_approvals ORDER BY operation, id",
        &[],
    )? {
        match current_text(row.text(2)? == "decided", &row.text(3)?) {
            Earlier::Current => {}
            Earlier::Rewritten(_) => stale.push((row.text(0)?, row.text(1)?)),
            Earlier::Unreadable => unreadable.push(row.text(1)?),
        }
    }
    Ok((stale, unreadable))
}

/// The request and its decision, expiring a pending request at `now`; `now` of zero never
/// expires.
fn status_in(
    tx: &mut Tx<'_>,
    operation: &str,
    id: &str,
    now: f64,
    revision: i64,
    limits: &ApprovalLimits,
) -> io::Result<Option<ApprovalStatus>> {
    let Some(row) = tx.query_opt(
        "SELECT state, record FROM ai6_approvals WHERE operation = $1 AND id = $2",
        &[operation.into(), id.into()],
    )?
    else {
        return Ok(None);
    };
    if row.text(0)? == "decided" {
        return from_json(&row.text(1)?, "green ink record")
            .map(|a| Some(ApprovalStatus::Decided(a)));
    }
    let request: ApprovalRequest = from_json(&row.text(1)?, "green ink record")?;
    if now > 0.0 && request.expires_at <= now {
        let approval = expired(&request);
        settle(tx, &approval, revision, limits)?;
        return Ok(Some(ApprovalStatus::Decided(approval)));
    }
    Ok(Some(ApprovalStatus::Pending(request)))
}

/// The Mission's requests with their decisions, naming the rows that do not decode.
fn mission_approvals_reading_in(
    tx: &mut Tx<'_>,
    operation: &str,
    mission: &str,
    now: f64,
    revision: i64,
    limits: &ApprovalLimits,
) -> io::Result<Reading<ApprovalStatus>> {
    let rows = tx.query(
        "SELECT id, state, record FROM ai6_approvals WHERE operation = $1 AND mission = $2 \
         ORDER BY seq, id",
        &[operation.into(), mission.into()],
    )?;
    let mut reading = Reading::default();
    for row in rows {
        let id = row.text(0)?;
        let record = row.text(2)?;
        if row.text(1)? == "decided" {
            match serde_json::from_str::<Approval>(&record) {
                Ok(approval) => reading.rows.push(ApprovalStatus::Decided(approval)),
                Err(_) => reading.unreadable.push(id),
            }
            continue;
        }
        let Ok(request) = serde_json::from_str::<ApprovalRequest>(&record) else {
            reading.unreadable.push(id);
            continue;
        };
        if now > 0.0 && request.expires_at <= now {
            let approval = expired(&request);
            settle(tx, &approval, revision, limits)?;
            reading.rows.push(ApprovalStatus::Decided(approval));
        } else {
            reading.rows.push(ApprovalStatus::Pending(request));
        }
    }
    Ok(reading)
}

/// As the reading, refusing when a row does not decode: a decision on a Mission's approvals
/// must not pass over one it cannot read.
fn mission_approvals_in(
    tx: &mut Tx<'_>,
    operation: &str,
    mission: &str,
    now: f64,
    revision: i64,
    limits: &ApprovalLimits,
) -> io::Result<Vec<ApprovalStatus>> {
    let reading = mission_approvals_reading_in(tx, operation, mission, now, revision, limits)?;
    match reading.notice() {
        Some(notice) => Err(invalid_data(format!("green ink: {notice}"))),
        None => Ok(reading.rows),
    }
}

/// Stores a decision in place of its pending request.
fn settle(
    tx: &mut Tx<'_>,
    approval: &Approval,
    revision: i64,
    limits: &ApprovalLimits,
) -> io::Result<()> {
    tx.execute(
        "UPDATE ai6_approvals SET state = 'decided', record = $3, revision = $4 \
         WHERE operation = $1 AND id = $2",
        &[
            approval.request.operation.as_str().into(),
            approval.request.id.as_str().into(),
            record_json(approval, limits)?.into(),
            revision.into(),
        ],
    )?;
    Ok(())
}

/// Stores `request`, pending, over the row it has.
fn put_pending(
    tx: &mut Tx<'_>,
    request: &ApprovalRequest,
    revision: i64,
    limits: &ApprovalLimits,
) -> io::Result<()> {
    tx.execute(
        "UPDATE ai6_approvals SET state = 'pending', record = $3, revision = $4 \
         WHERE operation = $1 AND id = $2",
        &[
            request.operation.as_str().into(),
            request.id.as_str().into(),
            record_json(request, limits)?.into(),
            revision.into(),
        ],
    )?;
    Ok(())
}

/// Adds a request to its Operation's records, counting it against its Mission's bound.
fn insert(
    tx: &mut Tx<'_>,
    request: &ApprovalRequest,
    state: &str,
    record: String,
    revision: i64,
    limits: &ApprovalLimits,
) -> io::Result<()> {
    let made = tx
        .query_opt(
            "SELECT count(*) FROM ai6_approvals WHERE operation = $1 AND mission = $2",
            &[
                request.operation.as_str().into(),
                request.mission.as_str().into(),
            ],
        )?
        .map_or(Ok(0), |row| row.int(0))?;
    let most = limits.mission_requests;
    if !most.allows(made + 1) {
        return Err(invalid_data(format!(
            "the Mission has made {most} green ink requests"
        )));
    }
    tx.execute(
        "INSERT INTO ai6_approvals (operation, id, mission, state, record, seq, revision) \
         VALUES ($1, $2, $3, $4, $5, $6, $6)",
        &[
            request.operation.as_str().into(),
            request.id.as_str().into(),
            request.mission.as_str().into(),
            state.into(),
            record.into(),
            revision.into(),
        ],
    )?;
    Ok(())
}

fn decided_in(tx: &mut Tx<'_>, operation: &str, id: &str) -> io::Result<Approval> {
    let row = tx
        .query_opt(
            "SELECT record FROM ai6_approvals WHERE operation = $1 AND id = $2 AND state = 'decided'",
            &[operation.into(), id.into()],
        )?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no decided green ink request"))?;
    from_json(&row.text(0)?, "green ink record")
}

fn classes_in(tx: &mut Tx<'_>, operation: &str) -> io::Result<Vec<ClassAuthorization>> {
    let rows = tx.query(
        "SELECT record FROM ai6_class_authorizations WHERE operation = $1 ORDER BY created_at, id",
        &[operation.into()],
    )?;
    let mut records = Vec::with_capacity(rows.len());
    for row in rows {
        if let Ok(record) = serde_json::from_str::<ClassAuthorization>(&row.text(0)?)
            && record.operation == operation
        {
            records.push(record);
        }
    }
    Ok(records)
}

fn put_class(
    tx: &mut Tx<'_>,
    record: &ClassAuthorization,
    revision: i64,
    limits: &ApprovalLimits,
) -> io::Result<()> {
    tx.execute(
        "INSERT INTO ai6_class_authorizations (operation, id, created_at, record, revision) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (operation, id) \
         DO UPDATE SET record = excluded.record, revision = excluded.revision",
        &[
            record.operation.as_str().into(),
            record.id.as_str().into(),
            record.created_at.into(),
            record_json(record, limits)?.into(),
            revision.into(),
        ],
    )?;
    Ok(())
}

impl SqlRegistry {
    /// Every decision stored for the Operation; a row that does not decode is named.
    fn decided_reading(&self, operation: &str) -> io::Result<Reading<Approval>> {
        self.read_lone(|tx| {
            let rows = tx.query(
                "SELECT id, record FROM ai6_approvals WHERE operation = $1 AND state = 'decided'",
                &[operation.into()],
            )?;
            let mut reading = Reading::default();
            for row in rows {
                match serde_json::from_str::<Approval>(&row.text(1)?) {
                    Ok(approval) if approval.request.operation == operation => {
                        reading.rows.push(approval);
                    }
                    Ok(_) => {}
                    Err(_) => reading.unreadable.push(row.text(0)?),
                }
            }
            Ok(reading)
        })
    }

    /// Overwrites the stored text of a request or decision, as a bad write or an older build
    /// would leave it.
    #[cfg(test)]
    pub(crate) fn corrupt_approval(&self, _state: &str, operation: &str, id: &str, record: &str) {
        self.write(|tx, _| {
            tx.execute(
                "UPDATE ai6_approvals SET record = $1 WHERE operation = $2 AND id = $3",
                &[record.into(), operation.into(), id.into()],
            )
            .map(drop)
        })
        .unwrap();
    }
}

impl ApprovalStore for SqlRegistry {
    fn migrate_approvals(&self) -> io::Result<ApprovalMigration> {
        // Read first: a write bumps the Registry's clock, which an open that finds nothing to
        // rewrite must not do.
        let (stale, mut unreadable) = self.read(earlier_rows)?;
        if stale.is_empty() {
            return Ok(ApprovalMigration {
                rewritten: 0,
                unreadable,
            });
        }
        // Each row is read again where it is written: another Station may have rewritten it.
        let (rewritten, still) = self.write(|tx, revision| {
            let (mut rewritten, mut still) = (0, Vec::new());
            for (operation, id) in &stale {
                let Some(row) = tx.query_opt(
                    "SELECT state, record FROM ai6_approvals WHERE operation = $1 AND id = $2",
                    &[operation.as_str().into(), id.as_str().into()],
                )?
                else {
                    continue;
                };
                match current_text(row.text(0)? == "decided", &row.text(1)?) {
                    Earlier::Current => {}
                    Earlier::Rewritten(text) => {
                        tx.execute(
                            "UPDATE ai6_approvals SET record = $3, revision = $4 \
                             WHERE operation = $1 AND id = $2",
                            &[
                                operation.as_str().into(),
                                id.as_str().into(),
                                text.into(),
                                revision.into(),
                            ],
                        )?;
                        rewritten += 1;
                    }
                    Earlier::Unreadable => still.push(id.clone()),
                }
            }
            Ok::<_, io::Error>((rewritten, still))
        })?;
        unreadable.extend(still);
        Ok(ApprovalMigration {
            rewritten,
            unreadable,
        })
    }

    fn check_approvals(&self) -> io::Result<ApprovalMigration> {
        let (stale, unreadable) = self.read(earlier_rows)?;
        Ok(ApprovalMigration {
            rewritten: stale.len(),
            unreadable,
        })
    }

    fn file_approval(
        &self,
        request: &ApprovalRequest,
        coalesce_incident: bool,
    ) -> io::Result<(ApprovalStatus, bool)> {
        let limits = &self.current_limits().approvals;
        request.validate(limits)?;
        self.write(|tx, revision| {
            if let Some(status) =
                status_in(tx, &request.operation, &request.id, 0.0, revision, limits)?
            {
                return Ok((status, false));
            }
            if coalesce_incident && !request.question {
                let statuses = mission_approvals_in(
                    tx,
                    &request.operation,
                    request.mission.as_str(),
                    request.requested_at,
                    revision,
                    limits,
                )?;
                if let Some(first) = first_open_decision(&statuses, false) {
                    return Ok((ApprovalStatus::Pending(first.clone()), false));
                }
            }
            let pending = tx
                .query_opt(
                    "SELECT count(*) FROM ai6_approvals WHERE operation = $1 AND state = 'pending'",
                    &[request.operation.as_str().into()],
                )?
                .map_or(Ok(0), |row| row.int(0))?;
            let most = limits.pending;
            if !most.allows(pending + 1) {
                return Err(invalid_data(format!(
                    "the Operation has {most} requests waiting for green ink"
                )));
            }
            insert(
                tx,
                request,
                "pending",
                record_json(request, limits)?,
                revision,
                limits,
            )?;
            Ok((ApprovalStatus::Pending(request.clone()), true))
        })
    }

    fn approval(&self, operation: &str, id: &str, now: f64) -> io::Result<Option<ApprovalStatus>> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        self.write(|tx, revision| {
            status_in(
                tx,
                operation,
                id,
                now,
                revision,
                &self.current_limits().approvals,
            )
        })
    }

    fn step_requests(&self, operation: &str, kind: &str) -> io::Result<Vec<ApprovalStatus>> {
        validate_registry_key(operation)?;
        self.read_lone(|tx| {
            let mut found = Vec::new();
            for row in tx.query(
                "SELECT state, record FROM ai6_approvals WHERE operation = $1",
                &[operation.into()],
            )? {
                let status = if row.text(0)? == "decided" {
                    serde_json::from_str::<Approval>(&row.text(1)?)
                        .ok()
                        .map(ApprovalStatus::Decided)
                } else {
                    serde_json::from_str::<ApprovalRequest>(&row.text(1)?)
                        .ok()
                        .map(ApprovalStatus::Pending)
                };
                if let Some(status) = status
                    && status.request().scope.kind == kind
                {
                    found.push(status);
                }
            }
            Ok(found)
        })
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
        self.write(|tx, revision| {
            let rows = tx.query(
                "SELECT id, record FROM ai6_approvals WHERE operation = $1 AND state = 'pending'",
                &[operation.into()],
            )?;
            let mut waiting = Vec::new();
            let mut unreadable = Vec::new();
            for row in rows {
                let Ok(request) = serde_json::from_str::<ApprovalRequest>(&row.text(1)?) else {
                    unreadable.push(row.text(0)?);
                    continue;
                };
                if request.operation != operation {
                    continue;
                }
                if request.expires_at <= now {
                    settle(
                        tx,
                        &expired(&request),
                        revision,
                        &self.current_limits().approvals,
                    )?;
                } else {
                    waiting.push(request);
                }
            }
            waiting.sort_by(|left, right| {
                left.requested_at
                    .total_cmp(&right.requested_at)
                    .then_with(|| left.id.cmp(&right.id))
            });
            Ok(Reading {
                rows: waiting,
                unreadable,
            })
        })
    }

    fn mission_approvals(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Vec<ApprovalStatus>> {
        validate_registry_key(operation)?;
        validate_registry_key(mission)?;
        self.write(|tx, revision| {
            mission_approvals_in(
                tx,
                operation,
                mission,
                now,
                revision,
                &self.current_limits().approvals,
            )
        })
    }

    fn mission_approvals_reading(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Reading<ApprovalStatus>> {
        validate_registry_key(operation)?;
        validate_registry_key(mission)?;
        self.write(|tx, revision| {
            mission_approvals_reading_in(
                tx,
                operation,
                mission,
                now,
                revision,
                &self.current_limits().approvals,
            )
        })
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
        self.write(|tx, revision| {
            Ok::<_, io::Error>(
                match status_in(
                    tx,
                    operation,
                    id,
                    ruling.at,
                    revision,
                    &self.current_limits().approvals,
                )? {
                    None => Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "no such green ink request",
                    )),
                    Some(ApprovalStatus::Decided(approval))
                        if approval.decision == ruling.decision
                            && (ruling.option.is_none() || approval.option == ruling.option) =>
                    {
                        Ok(approval)
                    }
                    Some(ApprovalStatus::Decided(approval)) => Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!(
                            "the request was already {}",
                            ai6_diptel::word_of(&approval.decision)
                        ),
                    )),
                    Some(ApprovalStatus::Pending(request)) => {
                        let approval = ruled(request, ruling)?;
                        settle(tx, &approval, revision, &self.current_limits().approvals)?;
                        Ok(approval)
                    }
                },
            )
        })?
    }

    fn revoke_approval(
        &self,
        operation: &str,
        id: &str,
        revocation: &Revocation,
    ) -> io::Result<Approval> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        validate_note(revocation.note.as_deref(), &self.current_limits().approvals)?;
        self.write(|tx, revision| {
            let mut approval = decided_in(tx, operation, id)?;
            if approval.decision != Decision::Approved {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "only an approval can be revoked",
                ));
            }
            if approval.revoked.is_none() {
                approval.revoked = Some(revocation.clone());
                settle(tx, &approval, revision, &self.current_limits().approvals)?;
            }
            Ok(approval)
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
        let decided = self.decided_reading(operation)?;
        Ok(Reading {
            rows: newest_expired(
                decided.rows,
                since,
                self.current_limits().approvals.expired_listed,
            ),
            unreadable: decided.unreadable,
        })
    }

    fn rejected_approvals(&self, operation: &str, since: f64) -> io::Result<Vec<Approval>> {
        Ok(self.rejected_approvals_reading(operation, since)?.rows)
    }

    fn rejected_approvals_reading(
        &self,
        operation: &str,
        since: f64,
    ) -> io::Result<Reading<Approval>> {
        validate_registry_key(operation)?;
        let decided = self.decided_reading(operation)?;
        Ok(Reading {
            rows: newest_rejected(
                decided.rows,
                since,
                self.current_limits().approvals.expired_listed,
            ),
            unreadable: decided.unreadable,
        })
    }

    fn rearm_approval(
        &self,
        operation: &str,
        id: &str,
        rearming: &Rearming,
        expires_at: f64,
    ) -> io::Result<ApprovalRequest> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        validate_rearming(rearming, expires_at, &self.current_limits().approvals)?;
        self.write(|tx, revision| {
            let approval = expired_undecided(status_in(
                tx,
                operation,
                id,
                rearming.at,
                revision,
                &self.current_limits().approvals,
            )?)?;
            let pending = tx
                .query_opt(
                    "SELECT count(*) FROM ai6_approvals WHERE operation = $1 AND state = 'pending'",
                    &[operation.into()],
                )?
                .map_or(Ok(0), |row| row.int(0))?;
            let most = self.current_limits().approvals.pending;
            if !most.allows(pending + 1) {
                return Err(invalid_data(format!(
                    "the Operation has {most} requests waiting for green ink"
                )));
            }
            let request = rearmed(approval.request, rearming, expires_at);
            put_pending(tx, &request, revision, &self.current_limits().approvals)?;
            Ok(request)
        })
    }

    fn enact_expired_approval(
        &self,
        operation: &str,
        id: &str,
        at: f64,
        expires_at: f64,
    ) -> io::Result<Approval> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let limits = &self.current_limits().approvals;
        // A request found expired is recorded as expired even though enacting it is refused.
        self.write(|tx, revision| {
            Ok::<_, io::Error>(match status_in(tx, operation, id, at, revision, limits)? {
                None => Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "no such green ink request",
                )),
                Some(ApprovalStatus::Pending(_)) => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "the request is still waiting",
                )),
                Some(ApprovalStatus::Decided(approval)) => {
                    enacted(approval.clone(), at, expires_at).and_then(|enacted| {
                        if enacted != approval {
                            settle(tx, &enacted, revision, limits)?;
                        }
                        Ok(enacted)
                    })
                }
            })
        })?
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
        self.write(|tx, revision| {
            let limits = &self.current_limits().approvals;
            Ok::<_, io::Error>(
                pending_for_amendment(status_in(tx, operation, id, now, revision, limits)?)
                    .and_then(|request| {
                        let request = amended(request, amendment, limits)?;
                        put_pending(tx, &request, revision, limits)?;
                        Ok(request)
                    }),
            )
        })?
    }

    fn mark_rearming_told(&self, operation: &str, id: &str, at: f64) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        self.write(|tx, revision| {
            let row = tx
                .query_opt(
                    "SELECT record FROM ai6_approvals \
                     WHERE operation = $1 AND id = $2 AND state = 'pending'",
                    &[operation.into(), id.into()],
                )?
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "no pending green ink request")
                })?;
            let mut request: ApprovalRequest = from_json(&row.text(0)?, "green ink record")?;
            if let Some(rearming) = request.rearmed.as_mut().filter(|r| r.told_at.is_none()) {
                rearming.told_at = Some(at);
                put_pending(tx, &request, revision, &self.current_limits().approvals)?;
            }
            Ok(())
        })
    }

    fn spend_approval(&self, operation: &str, id: &str, at: f64) -> io::Result<bool> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        self.write(|tx, revision| {
            let mut approval = decided_in(tx, operation, id)?;
            if approval.spent_at.is_some() || !approval.is_live(at) {
                return Ok(false);
            }
            approval.spent_at = Some(at);
            settle(tx, &approval, revision, &self.current_limits().approvals)?;
            Ok(true)
        })
    }

    fn mark_approval_notified(&self, operation: &str, id: &str, at: f64) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        self.write(|tx, revision| {
            let mut approval = decided_in(tx, operation, id)?;
            if approval.notified_at.is_none() {
                approval.notified_at = Some(at);
                settle(tx, &approval, revision, &self.current_limits().approvals)?;
            }
            Ok(())
        })
    }

    fn mark_approval_used(&self, operation: &str, id: &str, at: f64) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        self.write(|tx, revision| {
            let mut approval = decided_in(tx, operation, id)?;
            if approval.used_at.is_none() {
                approval.used_at = Some(at);
                settle(tx, &approval, revision, &self.current_limits().approvals)?;
            }
            Ok(())
        })
    }

    fn supersede_approval(&self, operation: &str, id: &str, run: &str) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        self.write(|tx, revision| {
            let mut approval = decided_in(tx, operation, id)?;
            if approval.superseded_by.is_none() {
                approval.superseded_by = Some(run.to_owned());
                settle(tx, &approval, revision, &self.current_limits().approvals)?;
            }
            Ok(())
        })
    }

    fn lapsed_approvals(&self, operation: &str, since: f64, now: f64) -> io::Result<Vec<Approval>> {
        validate_registry_key(operation)?;
        self.read_lone(|tx| {
            let mut decided = Vec::new();
            for row in tx.query(
                "SELECT record FROM ai6_approvals WHERE operation = $1 AND state = 'decided'",
                &[operation.into()],
            )? {
                if let Ok(approval) = serde_json::from_str::<Approval>(&row.text(0)?)
                    && approval.request.operation == operation
                {
                    decided.push(approval);
                }
            }
            Ok(never_used(decided, since, now))
        })
    }

    fn unused_approvals(&self, operation: &str, now: f64) -> io::Result<Vec<Approval>> {
        validate_registry_key(operation)?;
        self.read_lone(|tx| {
            let mut decided = Vec::new();
            for row in tx.query(
                "SELECT record FROM ai6_approvals WHERE operation = $1 AND state = 'decided'",
                &[operation.into()],
            )? {
                if let Ok(approval) = serde_json::from_str::<Approval>(&row.text(0)?)
                    && approval.request.operation == operation
                {
                    decided.push(approval);
                }
            }
            Ok(still_unused(decided, now))
        })
    }

    fn approve_by_class(
        &self,
        request: &ApprovalRequest,
        role: Option<&str>,
        clearance: &str,
        now: f64,
    ) -> io::Result<Option<Approval>> {
        request.validate(&self.current_limits().approvals)?;
        self.write(|tx, revision| {
            if status_in(
                tx,
                &request.operation,
                &request.id,
                0.0,
                revision,
                &self.current_limits().approvals,
            )?
            .is_some()
            {
                return Ok(None);
            }
            let classes = classes_in(tx, &request.operation)?;
            let Some((class, approval)) =
                match_class_approval(classes, request, role, clearance, now)
            else {
                return Ok(None);
            };
            put_class(tx, &class, revision, &self.current_limits().approvals)?;
            insert(
                tx,
                &approval.request,
                "decided",
                record_json(&approval, &self.current_limits().approvals)?,
                revision,
                &self.current_limits().approvals,
            )?;
            Ok(Some(approval))
        })
    }

    fn put_class_authorization(&self, record: &ClassAuthorization) -> io::Result<()> {
        record.validate(&self.current_limits().approvals)?;
        self.write(|tx, revision| {
            let held = tx
                .query(
                    "SELECT id FROM ai6_class_authorizations WHERE operation = $1",
                    &[record.operation.as_str().into()],
                )?
                .into_iter()
                .map(|row| row.text(0))
                .collect::<io::Result<Vec<_>>>()?;
            if held.contains(&record.id) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "the class authorisation identity is taken",
                ));
            }
            let most = self.current_limits().approvals.class_authorizations;
            if !most.allows(held.len() + 1) {
                return Err(invalid_data(format!(
                    "the Operation holds {most} class authorisations"
                )));
            }
            put_class(tx, record, revision, &self.current_limits().approvals)
        })
    }

    fn class_authorizations(&self, operation: &str) -> io::Result<Vec<ClassAuthorization>> {
        validate_registry_key(operation)?;
        self.read_lone(|tx| classes_in(tx, operation))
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
        self.write(|tx, revision| {
            let row = tx
                .query_opt(
                    "SELECT record FROM ai6_class_authorizations WHERE operation = $1 AND id = $2",
                    &[operation.into(), id.into()],
                )?
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "no such class authorisation")
                })?;
            let mut record: ClassAuthorization = from_json(&row.text(0)?, "green ink record")?;
            if record.revoked.is_none() {
                record.revoked = Some(Revocation::new(by, at, None));
                put_class(tx, &record, revision, &self.current_limits().approvals)?;
            }
            Ok(record)
        })
    }
}
