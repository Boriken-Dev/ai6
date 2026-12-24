//! The smaller record families: Agent roles, quarantines and Sleeper authorizations.

use crate::TimelineDetailKey;
use std::io;

use super::{SqlRegistry, bounded_json, from_json, timeline, to_json};
use crate::directorates::m::roster::AgentRole;
use crate::directorates::medical::quarantine::Incident;
use crate::directorates::registry::limits::QuarantineLimits;
use crate::directorates::registry::quarantine::{
    Quarantine, QuarantineStore, add_incident, quarantine_report, validate_quarantine,
};
use crate::directorates::registry::sleepers::{
    Fire, FireRequest, Sleeper, SleeperAuthorization, SleeperEvent, SleeperMark, SleeperStore,
    fire_event_round, fire_manual_round, fire_round,
};
use crate::directorates::registry::store::{
    AgentRoleStore, invalid_data, unix_time, validate_registry_key,
};
use crate::directorates::registry::timeline::TimelineEvent;

impl AgentRoleStore for SqlRegistry {
    fn put_agent_role(&self, operation: &str, role: &AgentRole) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(&role.id)?;
        role.validate()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.to_string()))?;
        let text = bounded_json(
            role,
            self.current_limits().agent_roles.record_bytes,
            "Agent role configuration",
        )?;
        self.write(|tx, revision| {
            let ids = tx
                .query(
                    "SELECT id FROM ai6_agent_roles WHERE operation = $1",
                    &[operation.into()],
                )?
                .into_iter()
                .map(|row| row.text(0))
                .collect::<io::Result<Vec<_>>>()?;
            let most = self.current_limits().agent_roles.records;
            if !ids.contains(&role.id) && !most.allows(ids.len() + 1) {
                return Err(invalid_data(format!(
                    "Operation has reached the {most} Agent role limit"
                )));
            }
            tx.execute(
                "INSERT INTO ai6_agent_roles (operation, id, role, revision) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (operation, id) DO UPDATE SET role = excluded.role, \
                 revision = excluded.revision",
                &[
                    operation.into(),
                    role.id.as_str().into(),
                    text.into(),
                    revision.into(),
                ],
            )?;
            Ok(())
        })
    }

    fn list_agent_roles(&self, operation: &str) -> io::Result<Vec<AgentRole>> {
        validate_registry_key(operation)?;
        let rows = self.read_lone(|tx| {
            tx.query(
                "SELECT id, role FROM ai6_agent_roles WHERE operation = $1 ORDER BY id",
                &[operation.into()],
            )
        })?;
        let mut roles = Vec::with_capacity(rows.len());
        for row in rows {
            if let Ok(role) = serde_json::from_str::<AgentRole>(&row.text(1)?)
                && role.validate().is_ok()
                && role.id == row.text(0)?
            {
                roles.push(role);
            }
        }
        Ok(roles)
    }

    fn agent_role(&self, operation: &str, key: &str) -> io::Result<Option<AgentRole>> {
        Ok(self
            .list_agent_roles(operation)?
            .into_iter()
            .filter(|role| key == role.id || key.starts_with(&format!("{}/", role.id)))
            .max_by_key(|role| role.id.len()))
    }

    fn remove_agent_role(&self, operation: &str, role_id: &str) -> io::Result<bool> {
        validate_registry_key(operation)?;
        validate_registry_key(role_id)?;
        self.write(|tx, _| {
            Ok(tx.execute(
                "DELETE FROM ai6_agent_roles WHERE operation = $1 AND id = $2",
                &[operation.into(), role_id.into()],
            )? > 0)
        })
    }
}

/// The stored scope of a quarantine: its Operation, or '' for every Operation.
fn scope(operation: Option<&str>) -> &str {
    operation.unwrap_or("")
}

fn quarantine_from(text: &str, limits: &QuarantineLimits) -> io::Result<Quarantine> {
    if !limits.record_bytes.allows(text.len()) {
        return Err(invalid_data("quarantine record exceeds the size limit"));
    }
    from_json(text, "quarantine record")
}

impl QuarantineStore for SqlRegistry {
    fn quarantine_agent(&self, record: &Quarantine) -> io::Result<Quarantine> {
        validate_quarantine(record)?;
        let text = to_json(record)?;
        self.write(|tx, revision| {
            let scope = scope(record.operation.as_deref());
            if let Some(row) = tx.query_opt(
                "SELECT record FROM ai6_quarantines WHERE agent = $1 AND scope = $2",
                &[record.agent.as_str().into(), scope.into()],
            )? {
                return quarantine_from(&row.text(0)?, &self.current_limits().quarantine);
            }
            let count = tx
                .query_opt("SELECT count(*) FROM ai6_quarantines", &[])?
                .map_or(Ok(0), |row| row.int(0))?;
            if !self.current_limits().quarantine.records.allows(count + 1) {
                return Err(io::Error::other("too many quarantine records"));
            }
            tx.execute(
                "INSERT INTO ai6_quarantines (agent, scope, record, revision) VALUES ($1, $2, $3, $4)",
                &[
                    record.agent.as_str().into(),
                    scope.into(),
                    text.into(),
                    revision.into(),
                ],
            )?;
            // In the same transaction, so no Station reads the raise once the quarantine is
            // stored.
            super::agents::remove_raises_in(
                tx,
                &record.agent,
                record.operation.as_deref(),
                &self.current_limits().clearance,
            )?;
            // A full or unreadable Agent record never keeps a quarantine from being stored.
            let _ = super::agents::count_in(
                tx,
                revision,
                &quarantine_report(record),
                &self.current_limits().agents,
            );
            Ok(record.clone())
        })
    }

    fn release_quarantine(&self, agent: &str, operation: Option<&str>) -> io::Result<bool> {
        self.write(|tx, _| {
            Ok(tx.execute(
                "DELETE FROM ai6_quarantines WHERE agent = $1 AND scope = $2",
                &[agent.into(), scope(operation).into()],
            )? > 0)
        })
    }

    fn quarantines(&self) -> io::Result<Vec<Quarantine>> {
        let rows = self.read_lone(|tx| tx.query("SELECT record FROM ai6_quarantines", &[]))?;
        let mut records = rows
            .into_iter()
            .map(|row| quarantine_from(&row.text(0)?, &self.current_limits().quarantine))
            .collect::<io::Result<Vec<_>>>()?;
        records.sort_by(|left, right| {
            (&left.agent, &left.operation).cmp(&(&right.agent, &right.operation))
        });
        Ok(records)
    }

    fn is_quarantined(&self, agent: &str, operation: Option<&str>) -> io::Result<bool> {
        Ok(self
            .quarantines()?
            .iter()
            .any(|record| record.covers(agent, operation)))
    }

    fn record_incident(&self, agent: &str, incident: Incident) -> io::Result<Vec<Incident>> {
        self.write(|tx, revision| {
            let mut history: Vec<Incident> = match tx.query_opt(
                "SELECT history FROM ai6_incidents WHERE agent = $1",
                &[agent.into()],
            )? {
                Some(row) => from_json(&row.text(0)?, "incident history")?,
                None => Vec::new(),
            };
            add_incident(&mut history, incident, &self.current_limits().quarantine);
            tx.execute(
                "INSERT INTO ai6_incidents (agent, history, revision) VALUES ($1, $2, $3) \
                 ON CONFLICT (agent) DO UPDATE SET history = excluded.history, \
                 revision = excluded.revision",
                &[agent.into(), to_json(&history)?.into(), revision.into()],
            )?;
            Ok(history)
        })
    }

    fn incidents(&self, agent: &str) -> io::Result<Vec<Incident>> {
        let row = self.read_lone(|tx| {
            tx.query_opt(
                "SELECT history FROM ai6_incidents WHERE agent = $1",
                &[agent.into()],
            )
        })?;
        match row {
            Some(row) => from_json(&row.text(0)?, "incident history"),
            None => Ok(Vec::new()),
        }
    }
}

impl SleeperStore for SqlRegistry {
    fn authorize_sleeper(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        authorized_by: &str,
        at: i64,
    ) -> io::Result<()> {
        sleeper.validate().map_err(invalid_data)?;
        sleeper
            .check_size(&self.current_limits().sleepers)
            .map_err(invalid_data)?;
        let event = TimelineEvent::new("sleeper", "authorized", operation, at as f64)
            .actor(authorized_by)
            .detail(TimelineDetailKey::Sleeper, name);
        self.write(|tx, revision| {
            tx.records()?.hold(&[&*timeline::TABLE])?;
            let replaced: Option<SleeperAuthorization> = tx
                .query_opt(
                    "SELECT record FROM ai6_sleeper_authorizations \
                     WHERE operation = $1 AND name = $2",
                    &[operation.into(), name.into()],
                )?
                .map(|row| from_json(&row.text(0)?, "Sleeper authorization"))
                .transpose()?;
            let record = SleeperAuthorization {
                fingerprint: sleeper.fingerprint(),
                authorized_by: authorized_by.to_owned(),
                at,
                disabled: replaced.as_ref().is_some_and(|approval| approval.disabled),
                mark: replaced.and_then(|approval| approval.mark),
                fire_request: None,
            };
            tx.execute(
                "INSERT INTO ai6_sleeper_authorizations (operation, name, record, revision) \
                 VALUES ($1, $2, $3, $4) ON CONFLICT (operation, name) \
                 DO UPDATE SET record = excluded.record, revision = excluded.revision",
                &[
                    operation.into(),
                    name.into(),
                    to_json(&record)?.into(),
                    revision.into(),
                ],
            )?;
            self.note_event(tx, &event)
        })
    }

    fn sleeper_authorization(
        &self,
        operation: &str,
        name: &str,
    ) -> io::Result<Option<SleeperAuthorization>> {
        self.read_lone(|tx| {
            tx.query_opt(
                "SELECT record FROM ai6_sleeper_authorizations WHERE operation = $1 AND name = $2",
                &[operation.into(), name.into()],
            )?
            .map(|row| from_json(&row.text(0)?, "Sleeper authorization"))
            .transpose()
        })
    }

    fn revoke_sleeper(&self, operation: &str, name: &str) -> io::Result<bool> {
        self.write(|tx, _| {
            tx.records()?.hold(&[&*timeline::TABLE])?;
            let removed = tx.execute(
                "DELETE FROM ai6_sleeper_authorizations WHERE operation = $1 AND name = $2",
                &[operation.into(), name.into()],
            )? > 0;
            if removed && let Ok(at) = unix_time() {
                let event = TimelineEvent::new("sleeper", "revoked", operation, at)
                    .detail(TimelineDetailKey::Sleeper, name);
                self.note_event(tx, &event)?;
            }
            Ok(removed)
        })
    }

    fn set_sleeper_disabled(
        &self,
        operation: &str,
        name: &str,
        disabled: bool,
        by: &str,
        at: i64,
    ) -> io::Result<bool> {
        let kind = if disabled { "disabled" } else { "enabled" };
        let event = TimelineEvent::new("sleeper", kind, operation, at as f64)
            .actor(by)
            .detail(TimelineDetailKey::Sleeper, name);
        self.write(|tx, revision| {
            tx.records()?.hold(&[&*timeline::TABLE])?;
            let approval: Option<SleeperAuthorization> = tx
                .query_opt(
                    "SELECT record FROM ai6_sleeper_authorizations                      WHERE operation = $1 AND name = $2",
                    &[operation.into(), name.into()],
                )?
                .map(|row| from_json(&row.text(0)?, "Sleeper authorization"))
                .transpose()?;
            let Some(mut approval) = approval else {
                return Ok(false);
            };
            approval.disabled = disabled;
            tx.execute(
                "UPDATE ai6_sleeper_authorizations SET record = $3, revision = $4                  WHERE operation = $1 AND name = $2",
                &[
                    operation.into(),
                    name.into(),
                    to_json(&approval)?.into(),
                    revision.into(),
                ],
            )?;
            self.note_event(tx, &event)?;
            Ok(true)
        })
    }

    fn mark_sleeper(&self, operation: &str, name: &str, mark: &SleeperMark) -> io::Result<bool> {
        self.write(|tx, revision| {
            let approval: Option<SleeperAuthorization> = tx
                .query_opt(
                    "SELECT record FROM ai6_sleeper_authorizations \
                     WHERE operation = $1 AND name = $2",
                    &[operation.into(), name.into()],
                )?
                .map(|row| from_json(&row.text(0)?, "Sleeper authorization"))
                .transpose()?;
            let Some(mut approval) = approval else {
                return Ok(false);
            };
            approval.mark = Some(mark.clone());
            tx.execute(
                "UPDATE ai6_sleeper_authorizations SET record = $3, revision = $4 \
                 WHERE operation = $1 AND name = $2",
                &[
                    operation.into(),
                    name.into(),
                    to_json(&approval)?.into(),
                    revision.into(),
                ],
            )?;
            Ok(true)
        })
    }

    fn fire_sleeper(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        window: i64,
        received_by: &str,
    ) -> io::Result<Fire> {
        fire_round(self, (operation, name, sleeper), window, received_by)
    }

    fn fire_sleeper_event(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        event: &SleeperEvent,
        received_by: &str,
    ) -> io::Result<Fire> {
        fire_event_round(self, (operation, name, sleeper), event, received_by)
    }

    fn fire_sleeper_manual(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        window: (&str, &str),
        received_by: &str,
    ) -> io::Result<Fire> {
        fire_manual_round(self, (operation, name, sleeper), window, received_by)
    }

    fn set_sleeper_fire_request(
        &self,
        operation: &str,
        name: &str,
        request: Option<&FireRequest>,
    ) -> io::Result<bool> {
        self.write(|tx, revision| {
            let approval: Option<SleeperAuthorization> = tx
                .query_opt(
                    "SELECT record FROM ai6_sleeper_authorizations \
                     WHERE operation = $1 AND name = $2",
                    &[operation.into(), name.into()],
                )?
                .map(|row| from_json(&row.text(0)?, "Sleeper authorization"))
                .transpose()?;
            let Some(mut approval) = approval else {
                return Ok(false);
            };
            approval.fire_request = request.cloned();
            tx.execute(
                "UPDATE ai6_sleeper_authorizations SET record = $3, revision = $4 \
                 WHERE operation = $1 AND name = $2",
                &[
                    operation.into(),
                    name.into(),
                    to_json(&approval)?.into(),
                    revision.into(),
                ],
            )?;
            Ok(true)
        })
    }
}
