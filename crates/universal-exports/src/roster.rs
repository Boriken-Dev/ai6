//! Roster administration: the Operations, Agents, Agent roles, cover policies and Moneypenny's
//! settings every Station reads, edited through a roster source that takes changes (a SQL
//! roster).
//!
//! Every Station polls the same source, so an accepted change reaches each without a restart.
//! The source checks the whole roster before it keeps a change: a refused edit changes
//! nothing, and is audited as an accepted one is. The routes need `roster.read` or
//! `roster.manage` on the resource `config:roster`. A write may name the revision of the record
//! it read in `If-Match`, so an edit made meanwhile is not overwritten.

use ai6::{
    AssistantSettings, AuditRecord, ConfigRecord, Person, RosterError, RosterErrorKind,
    StoredRecord,
};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access_admin::token;
use crate::inline_seal::Moved;
use crate::{
    ApiError, Gateway, GatewayError, bearer, resolve_user, resource_action_allowed, unix_timestamp,
};

pub(crate) use self::apply::*;
pub use self::effective::*;
pub use self::findings::*;
pub(crate) use self::history::*;
pub(crate) use self::write::*;
mod apply;
mod write;
mod history;
mod findings;
mod effective;

/// The authorization resource of the roster.
pub(crate) const ROSTER_RESOURCE: &str = "config:roster";
/// One roster record as its source holds it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RosterRecord {
    /// The Operation key, Agent codename, role ID, cover name, or `assistant`.
    pub key: String,
    /// The keys of the record's table in the configuration files.
    pub definition: StoredRecord,
    /// A digest of the stored record, for `If-Match` on a write.
    pub revision: String,
    /// Effective settings that differ from their defaults.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub settings_differ: Vec<String>,
}

/// The records of one kind.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RosterRecords {
    /// `operations`, `agents`, `roles`, `covers` or `assistant` (at most one record, keyed
    /// `settings`).
    pub kind: String,
    /// The roster revision they were read at, in decimal; Stations report the revision they
    /// run at check-in.
    pub revision: String,
    /// Whether the source takes edits.
    pub writable: bool,
    /// The records, by key.
    pub records: Vec<RosterRecord>,
}

/// The resolved roster, or `None` when the source cannot be read.
fn roster_of(source: &dyn ai6::ConfigProvider) -> Option<ai6::Roster> {
    source.load("").ok().map(|snapshot| snapshot.roster)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ai6::directorates::registry::backend::*;
    use axum::http::StatusCode;
    use serde_json::json;

    use crate::controls::tests::{Served, served_with_roster};

    const ROLES: &str = r#"
        [role.roster-readers]
        actions = ["roster.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:roster"
        role = "roster-readers"

        [role.roster-managers]
        actions = ["roster.read", "roster.manage", "audit.read"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:roster"
        role = "roster-managers"
    "#;

    async fn call(
        served: &Served,
        token: &str,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> reqwest::Response {
        let request = reqwest::Client::new()
            .request(method, format!("{}/v1/user/{path}", served.base))
            .bearer_auth(token);
        match body {
            Some(body) => request.json(&body),
            None => request,
        }
        .send()
        .await
        .unwrap()
    }

    fn audits(served: &Served, action: &str) -> Vec<ai6::AuditRecord> {
        served
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == action)
            .collect()
    }

    #[tokio::test]
    async fn without_a_roster_source_the_routes_are_unavailable() {
        let served = served_with_roster(ROLES, None).await;
        let response = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "roster/agents",
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    const CONFIG_ROLES: &str = r#"
        [role.config-readers]
        actions = ["config.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:charge"
        role = "config-readers"

        [role.config-managers]
        actions = ["config.read", "config.manage"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:charge"
        role = "config-managers"
    "#;

    /// A gateway whose roster holds Operation `G`, Agent `007` and a charge at each of `scopes`;
    /// its Registry knows Stations `hq` and `worker`.
    async fn charged(
        scopes: &[&str],
    ) -> (
        Served,
        Arc<ai6::SqlProvider>,
        crate::controls::tests::CaseDir,
    ) {
        use ai6::{ConfigProvider, ConfigRecord};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(ai6::SqlProvider::open(&location).unwrap());
        let global = ai6::ConfigScope::Global;
        source
            .put(
                ConfigRecord::Operation,
                &global,
                "G",
                &crate::rec(json!({"roster": ["007"]})),
            )
            .unwrap();
        source
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &crate::rec(json!({"handler": "mock-agent", "clearance": "00"})),
            )
            .unwrap();
        for scope in scopes {
            source
                .put(
                    ConfigRecord::Charge,
                    &global,
                    scope,
                    &crate::rec(json!({"agent": "007"})),
                )
                .unwrap();
        }
        let served = served_with_roster(CONFIG_ROLES, Some(source.clone())).await;
        (served, source, directory)
    }

    fn held_charges(source: &ai6::SqlProvider) -> Vec<String> {
        use ai6::ConfigProvider;
        source
            .load("")
            .unwrap()
            .roster
            .charges()
            .keys()
            .cloned()
            .collect()
    }

    #[cfg(feature = "cli")]
    fn sql_source(directory: &crate::controls::tests::CaseDir) -> (Arc<ai6::SqlProvider>, String) {
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        (
            Arc::new(ai6::SqlProvider::open(&location).unwrap()),
            location,
        )
    }

    #[cfg(feature = "cli")]
    /// One apply, answered with its status and body.
    async fn post_apply(
        served: &Served,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let response = call(
            served,
            &served.operator,
            reqwest::Method::POST,
            "resources/apply",
            Some(body),
        )
        .await;
        (response.status(), response.json().await.unwrap())
    }

    #[cfg(feature = "cli")]
    /// An Operation with a Source and a standing Sleeper, applied.
    async fn with_sleepers(served: &Served) {
        let (status, first) = post_apply(
            served,
            json!({"records": [
                {"kind": "role", "key": "intake", "definition": {"purpose": "Take in.", "policy": "Report."}},
                {"kind": "agent", "key": "007", "definition": {"handler": "mock-agent", "roles": ["intake"]}},
                {"kind": "operations", "key": "G", "definition": {"roster": ["007"],
                    "sources": {"board": {"provider": "github", "repo": "o/board"}},
                    "sleepers": {"nightly": {"schedule": "0 3 * * *", "title": "Night",
                        "agent": "007", "role": "intake", "standing": true}}}},
            ]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{first}");
    }

    fn provider(id: &str, kind: &str, schema: Option<serde_json::Value>) -> serde_json::Value {
        let mut entry = json!({
            "id": id, "name": id, "version": "1", "kinds": [kind],
            "digest": format!("sha256:{id}")
        });
        if let Some(schema) = schema {
            entry["schema"] = schema;
            entry["form"] = json!({"fields": {}});
        }
        entry
    }

    /// What the tests below read and write: the `station` and `policies` records, as the operator.
    const POLICY_ROLES: &str = r#"
        [role.policy-managers]
        actions = ["config.read", "config.manage"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:station"
        role = "policy-managers"

        [[rule]]
        subject = "person:operator-007"
        scope = "config:policies"
        role = "policy-managers"
    "#;

    /// A `policies` record that uses `lab`, which refuses a PIN.
    fn lab_refusing_a_pin() -> serde_json::Value {
        json!({
            "use": "lab",
            "policy": {"lab": {
                "from": "default",
                "rules": {"station": {"peers.pin": {
                    "expect": "equal", "value": "false", "on_unmet": "refuse",
                    "note": "a PIN is a short secret",
                }}},
            }},
        })
    }
}
