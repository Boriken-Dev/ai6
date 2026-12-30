//! Agent roles in SQL: one row per Operation and role, holding its record as JSON.

use std::io;

use super::{SqlRegistry, bounded_json};
use crate::directorates::m::roster::AgentRole;
use crate::directorates::registry::newer::{self, Kind};
use crate::directorates::registry::store::{AgentRoleStore, invalid_data, validate_registry_key};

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
            let id = row.text(0)?;
            match serde_json::from_str::<AgentRole>(&row.text(1)?) {
                Ok(role) if role.validate().is_ok() && role.id == id => roles.push(role),
                _ => newer::left_out(Kind::AgentRole, &id),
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
