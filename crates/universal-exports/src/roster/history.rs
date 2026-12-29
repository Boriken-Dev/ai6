//! The kept versions of a record and who changed it.

use super::*;

pub(crate) async fn audit(
    gateway: &Gateway,
    person: &Person,
    resource: &str,
    action: &str,
    target: &str,
) -> Result<(), ApiError> {
    audit_actor(gateway, &crate::actor_of(person), resource, action, target).await
}

/// [`audit`] for an actor that is no person: the gateway's own sweep.
pub(crate) async fn audit_actor(
    gateway: &Gateway,
    actor: &str,
    resource: &str,
    action: &str,
    target: &str,
) -> Result<(), ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let record = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: actor.to_owned(),
        action: action.to_owned(),
        operation: String::new(),
        resource: Some(resource.to_owned()),
        target: ai6::bounds::one_line_cut(target, gateway.config.unex().text.roster_target_bytes),
        at: unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.record_audit(&record))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

/// A record as the history keeps it: as a read of it shows it, a credential as `<redacted>`, so no kept
/// definition holds a secret the live record has since lost or moved into a stored one. A pool's kinds are not asked of the hosts here, so
/// every text of an account's settings is taken for a credential.
pub(crate) fn shown_in_history(
    record: ConfigRecord,
    live: Option<&StoredRecord>,
    definition: &mut StoredRecord,
) {
    match record {
        ConfigRecord::Unex => crate::config_secrets::redact_unex_as(definition, live),
        ConfigRecord::Pool => crate::config_secrets::redact_pool(definition, &[]),
        other => {
            if let Some(live) = live {
                crate::config_secrets::redact_since_named(definition, live);
            }
            crate::config_secrets::redact_family(other, definition);
        }
    }
}

/// One definition of a record the store kept.
#[derive(Serialize)]
pub(crate) struct KeptVersion {
    /// The configuration revision it was stored at, in decimal; `0` for what the record held before
    /// versions were kept.
    revision: String,
    /// When it was stored, in Unix seconds; `0` when that is not known.
    at: i64,
    /// Who stored it; empty when not known.
    person: String,
    /// The definition as a read of the record shows it: a credential is `<redacted>`.
    definition: StoredRecord,
}

/// The versions kept of one record, newest first.
#[derive(Serialize)]
pub(crate) struct KeptVersions {
    pub(crate) versions: Vec<KeptVersion>,
}

/// `GET /v1/user/resources/{kind}/{key}/history`: the last definitions the store kept of one
/// record, newest first. Needs the family's read action.
pub(crate) async fn history(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((kind, key)): Path<(String, String)>,
    Query(scoped): Query<Scoped>,
) -> Result<Json<KeptVersions>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let family = family_of(&kind)?;
    let scope = scope_of(family.record, &scoped)?;
    require(&gateway, &person, &family, family.read).await?;
    checked_key(&key, gateway.config.unex().text.roster_key_bytes)?;
    let source = source(&gateway)?;
    let record = family.record;
    let reports = match record {
        // Kept with every text that may be a credential hidden.
        ConfigRecord::Unex | ConfigRecord::Pool => Vec::new(),
        _ => crate::providers::every_host(&gateway).await?,
    };
    let kept = tokio::task::spawn_blocking(move || source.versions(record, &scope, &key))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|error| match error.kind() {
            RosterErrorKind::ReadOnly => ApiError::from(GatewayError::Conflict),
            _ => ApiError::unavailable(),
        })?;
    Ok(Json(KeptVersions {
        versions: kept
            .into_iter()
            .map(|mut version| {
                crate::config_secrets::redact_reported(record, &mut version.definition, &reports);
                KeptVersion {
                    revision: version.revision.to_string(),
                    at: version.at,
                    person: version.person,
                    definition: version.definition,
                }
            })
            .collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use crate::controls::tests::served_with_roster;
    use ai6::directorates::registry::backend::*;
    use axum::http::StatusCode;
    use serde_json::json;
    use std::sync::Arc;

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_edit_writes_through_the_source_and_a_bad_one_is_refused_and_audited() {
        use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        source
            .put(
                ConfigRecord::Operation,
                &ai6::ConfigScope::Global,
                "G",
                &crate::rec(json!({"roster": ["007"]})),
            )
            .unwrap();
        source
            .put(
                ConfigRecord::Agent,
                &ai6::ConfigScope::Global,
                "007",
                &crate::rec(json!({"handler": "mock-agent", "priority": 1})),
            )
            .unwrap();
        let served = served_with_roster(ROLES, Some(source.clone())).await;

        let profile: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "profile",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(
            profile["roster"],
            json!(["roster.read", "roster.manage", "audit.read"])
        );

        let listed: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/agents",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(listed["kind"], "agents");
        assert_eq!(listed["writable"], true);
        assert_eq!(
            listed["records"],
            json!([{
                "key": "007",
                "definition": {"handler": "mock-agent", "priority": 1},
                "revision": listed["records"][0]["revision"].clone(),
            }])
        );
        let viewer_edit = call(
            &served,
            &served.viewer,
            reqwest::Method::PUT,
            "roster/agents/007",
            Some(json!({"handler": "mock-agent", "priority": 9})),
        )
        .await;
        assert_eq!(viewer_edit.status(), StatusCode::FORBIDDEN);

        let edited = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/agents/007",
            Some(json!({"handler": "mock-agent", "priority": 9})),
        )
        .await;
        assert_eq!(edited.status(), StatusCode::OK);
        let edited: serde_json::Value = edited.json().await.unwrap();
        let revision = source.revision("").unwrap();
        assert_eq!(edited["revision"], revision.get().to_string());
        assert_eq!(
            source
                .load("")
                .unwrap()
                .roster
                .agent(Some("G"), "007")
                .unwrap()
                .priority,
            9
        );
        let updates = audits(&served, "roster.update");
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].actor, "operator-007");
        assert_eq!(updates[0].resource.as_deref(), Some("config:roster"));
        assert_eq!(updates[0].target, "agent 007");

        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/agents/009",
            Some(json!({"clearance": "root"})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let refused: serde_json::Value = refused.json().await.unwrap();
        assert!(
            refused["refused"].as_str().unwrap().contains("clearance"),
            "{refused}"
        );
        assert_eq!(source.revision("").unwrap(), revision, "nothing changed");
        let refusals = audits(&served, "roster.refused");
        assert_eq!(refusals.len(), 1);
        assert!(
            refusals[0].target.starts_with("agent 009: "),
            "{refusals:?}"
        );

        let audit: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "audit",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        let actions = audit
            .as_array()
            .unwrap()
            .iter()
            .map(|record| record["action"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(actions.contains(&"roster.refused"), "{actions:?}");

        let missing = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/roles/nobody",
            None,
        )
        .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        let unknown = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "roster/compartments",
            None,
        )
        .await;
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    }

    /// By the provider's schema, since the setting's name does not say it holds one.
    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_providers_credential_shows_in_no_history_and_in_no_effective_operation() {
        use ai6::ConfigProvider as _;

        let directory = crate::controls::tests::CaseDir::new();
        let (source, _) = sql_source(&directory);
        let served =
            served_with_roster(&format!("{ROLES}{CONFIG_ROLES}"), Some(source.clone())).await;
        let check_in = |id: &str| {
            let provider = json!({
                "id": id, "name": id, "version": "0", "kinds": ["ai6_source"], "digest": "",
                "schema": {"type": "object", "properties": {
                    "unlock": {"type": "string", "x-sensitive": true, "x-section": "agent"},
                    "board": {"type": "string", "x-section": "agent"},
                }},
            });
            serde_json::from_value(json!({"providers": [provider]})).unwrap()
        };
        served.registry.check_in("hq", check_in("tracker")).unwrap();
        let planted = "hunter2-planted";
        for board in ["first", "second"] {
            // Stored as from before a write sealed one.
            source
                .put(
                    ai6::ConfigRecord::Operation,
                    &ai6::ConfigScope::Global,
                    "G",
                    &crate::rec(json!({"path": "/srv/g", "sources": {"desk": {
                        "provider": "tracker", "unlock": planted, "board": board
                    }}})),
                )
                .unwrap();
        }
        let read = async |path: &str| {
            let answer = call(&served, &served.operator, reqwest::Method::GET, path, None).await;
            assert_eq!(answer.status(), StatusCode::OK, "{path}");
            answer.json::<serde_json::Value>().await.unwrap()
        };
        let history = read("resources/operations/G/history").await;
        let versions = history["versions"].as_array().unwrap();
        assert!(versions.len() >= 2, "{history}");
        for (version, board) in versions.iter().zip(["second", "first"]) {
            let desk = &version["definition"]["sources"]["desk"];
            assert_eq!(desk["unlock"], "<redacted>", "{version}");
            assert_eq!(desk["board"], board, "{version}");
        }
        let effective = "roster/operation/G/effective";
        let shown = read(effective).await;
        let desk = &shown["definition"]["sources"]["desk"];
        assert_eq!(desk["unlock"], "<redacted>", "{shown}");
        assert_eq!(desk["board"], "second", "{shown}");

        // With no host to say which of its settings are credentials, no text of it is shown.
        served.registry.check_in("hq", check_in("other")).unwrap();
        let shown = read(effective).await;
        let desk = &shown["definition"]["sources"]["desk"];
        assert_eq!(desk["unlock"], "<redacted>", "{shown}");
        assert_eq!(desk["board"], "<redacted>", "{shown}");
    }
}
