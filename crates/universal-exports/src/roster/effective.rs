//! The effective bound of an Operation: its ceiling and what narrows it.

use super::*;

/// One Operation as its Stations resolve it: its definition with its ancestors' keys layered
/// in, and which Operation wrote each key.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EffectiveOperation {
    /// Operation codename.
    pub operation_id: String,
    /// The Station the view was asked for; its `[ops]` mapping and base are applied to
    /// `checkout`. Absent when none was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub station: Option<String>,
    /// The checkout path that Station reads: the Operation's `path` after its `[ops] paths`
    /// and `base`. Absent when no Station was asked for or the Operation has no `path`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
    /// The Operations it is subordinate to, nearest first.
    pub lineage: Vec<String>,
    /// Whether it takes policy from its ancestors.
    pub inherit: bool,
    /// The keys of its `[operation.<id>]` table with its ancestors' layered in, before
    /// presets and defaults; a key no Operation wrote has its default and is absent.
    pub definition: StoredRecord,
    /// Each written key, dotted (`green_ink.kinds`), and the Operation that wrote it.
    pub origins: std::collections::BTreeMap<String, String>,
    /// What binds an Operation placed under this one: for each locked key, the tightest
    /// ceiling among this Operation and its ancestors.
    pub locks_below: Vec<EffectiveCeiling>,
    /// The roster revision it was read at, in decimal.
    pub revision: String,
    /// The restrictions an exposed Run of the Operation is held to, once its exposure preset and
    /// its own `restrict` list are applied, in a stable order: what `definition` alone does not
    /// say for a preset.
    pub exposure_restrictions: Vec<ai6::Restriction>,
}

/// One locked key's ceiling for an Operation placed under another.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EffectiveCeiling {
    /// The locked key, as `locked` lists it (`clearance`, `budget.mission_cost_usd`).
    pub key: String,
    /// The Operation whose value is the ceiling.
    pub ancestor: String,
    /// The ceiling as a person reads it.
    pub shown: String,
    /// The values a child may hold.
    pub bound: EffectiveBound,
}

/// The values a child may hold under an [`EffectiveCeiling`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EffectiveBound {
    /// A number no higher than `most`, in micro-dollars when `usd`.
    AtMost {
        /// The highest value.
        most: u64,
        /// Whether `most` is micro-dollars.
        usd: bool,
    },
    /// One of these names.
    OneOf {
        /// The names a child may hold.
        allowed: Vec<String>,
    },
    /// Only on.
    On,
}

impl From<ai6::directorates::m::locks::Bound> for EffectiveBound {
    fn from(bound: ai6::directorates::m::locks::Bound) -> Self {
        use ai6::directorates::m::locks::Bound;
        match bound {
            Bound::AtMost { most, usd } => Self::AtMost { most, usd },
            Bound::OneOf(allowed) => Self::OneOf { allowed },
            Bound::On => Self::On,
        }
    }
}

/// What the write that took the roster from `before` to `after` does to a parent's ceilings: a
/// subtree cap raised or lifted, a key dropped from `locked`, a locked value raised, an
/// Operation removed with a cap or a lock.
pub(super) fn ceiling_changes(
    before: Option<ai6::Roster>,
    after: Option<ai6::Roster>,
) -> Vec<String> {
    match (before, after) {
        (Some(before), Some(after)) => {
            ai6::directorates::m::locks::ceiling_changes(&before, &after)
        }
        _ => vec![UNREADABLE.to_owned()],
    }
}

/// Audits what an accepted Operation write did to the ceilings, once, after its own audit row.
pub(super) async fn audit_ceilings(
    gateway: &Gateway,
    person: &Person,
    resource: &str,
    target: &str,
    lines: &[String],
) -> Result<(), ApiError> {
    if lines.is_empty() {
        return Ok(());
    }
    audit(
        gateway,
        person,
        resource,
        "roster.bounds_changed",
        &format!("{target}: {}", lines.join("; ")),
    )
    .await
}

/// `GET /v1/user/roster/operation/{id}/effective`: needs `roster.read`.
pub(crate) async fn effective(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(scoped): Query<Scoped>,
) -> Result<Json<EffectiveOperation>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    checked_key(&id, gateway.config.unex().text.roster_key_bytes)?;
    if !resource_action_allowed(&gateway, person, ROSTER_RESOURCE.to_owned(), "roster.read").await?
    {
        return Err(ApiError::forbidden());
    }
    let station = scoped.station.filter(|station| !station.is_empty());
    if let Some(station) = &station {
        checked_key(station, gateway.config.unex().text.roster_key_bytes)?;
    }
    let source = source(&gateway)?;
    let reports = crate::providers::every_host(&gateway)
        .await
        .unwrap_or_default();
    let scope = station.clone().unwrap_or_default();
    let snapshot = tokio::task::spawn_blocking(move || source.load(&scope))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::unavailable())?;
    let operation = snapshot
        .roster
        .operation(&id)
        .map_err(|_| ApiError::not_found())?;
    let mut definition =
        StoredRecord::from_value(&guatiao::Value::from(operation.definition().clone()))
            .unwrap_or_default();
    crate::config_secrets::redact_settings(ConfigRecord::Operation, &mut definition, &reports);
    Ok(Json(EffectiveOperation {
        checkout: station
            .as_ref()
            .and(operation.path.as_ref())
            .map(|path| path.to_string_lossy().into_owned()),
        station,
        operation_id: operation.id.clone(),
        lineage: snapshot
            .roster
            .lineage(&operation.id)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        inherit: operation.inherit,
        definition,
        origins: operation.origins().clone(),
        locks_below: ai6::directorates::m::locks::ceilings_below(&snapshot.roster, &operation.id)
            .into_iter()
            .map(|ceiling| EffectiveCeiling {
                key: ceiling.key,
                ancestor: ceiling.ancestor,
                shown: ceiling.shown,
                bound: ceiling.bound.into(),
            })
            .collect(),
        revision: snapshot.revision.get().to_string(),
        exposure_restrictions: operation.exposure.restrictions().collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use crate::controls::tests::{Served, served_with_roster};
    use ai6::directorates::registry::backend::*;
    use axum::http::StatusCode;
    use serde_json::json;
    use std::sync::Arc;

    const SETTINGS_ROLES: &str = r#"
        [role.readers]
        actions = ["roster.read", "config.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:roster"
        role = "readers"

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:theater"
        role = "readers"
    "#;

    #[tokio::test]
    async fn fixed_json_provider_settings_in_theater_and_source_records_are_served_as_stored() {
        let directory = crate::controls::tests::CaseDir::new();
        std::fs::write(
            directory.path().join("theaters.toml"),
            "[theater.lab]\naccess = { transport = { provider = \"mock-box\", config = { zeta = \"last\", alpha = 1, big = 9007199254740993, ratio = 1.5, whole = 2.0, on = true, list = [1, \"two\", { k = [] }], nested = { z = 1, a = { y = \"x\" } }, text = \"caf\u{e9}\" } } }\n\
             [theater.maker]\naccess = { ephemeral = { provider = \"container\", config = { image = \"fedora:44\", limit = 4096 }, keep_failed = 2 } }\n",
        )
        .unwrap();
        std::fs::write(
            directory.path().join("operations.toml"),
            "[operation.G]\npath = \"/srv/g\"\n\
             [operation.G.sources]\njira = \"GUA\"\n\
             [operation.G.sources.board]\nprovider = \"github\"\nrepo = \"o/board\"\nzeta = \"last\"\nalpha = 1\nratio = 1.5\nwhole = 2.0\non = true\nlabels = [\"ai6:ready\", \"triage\"]\nnested = { z = 1, a = { y = \"x\" } }\ninterval_secs = 120\nretakes = 2\n",
        )
        .unwrap();
        let source = Arc::new(ai6::FileProvider::new(directory.path()));
        let served = served_with_roster(SETTINGS_ROLES, Some(source)).await;
        // Reported, with a schema that marks no credential: of one no host reports a text is held back.
        let entry = |id: &str, kind: &str| {
            provider(id, kind, Some(json!({"type": "object", "properties": {}})))
        };
        served
            .registry
            .check_in(
                "worker",
                serde_json::from_value(json!({"providers": [
                    entry("mock-box", "host_exec"),
                    entry("container", "ai6_theater_provider"),
                    entry("github", "ai6_source"),
                ]}))
                .unwrap(),
            )
            .unwrap();
        let get = |path: &'static str| {
            let served = &served;
            async move {
                let response = call(served, &served.viewer, reqwest::Method::GET, path, None).await;
                assert_eq!(response.status(), StatusCode::OK, "{path}");
                response.json::<serde_json::Value>().await.unwrap()
            }
        };
        let theaters = get("roster/theaters").await;
        let operations = get("roster/operations").await;
        let effective = get("roster/operation/G/effective").await;
        let form = get("roster/theaters/schema").await;
        let operation_form = get("roster/operations/schema").await;
        let pick = |value: &serde_json::Value, key: &str| value[key].clone();
        assert_eq!(
            serde_json::json!({
                "theaters": theaters["records"],
                "operations": operations["records"],
                "effective": pick(&effective, "definition"),
                "origins": pick(&effective, "origins"),
            }),
            serde_json::json!({
                "theaters": [
                    {
                        "key": "lab",
                        "definition": {"access": {"transport": {
                            "provider": "mock-box",
                            "config": {
                                "zeta": "last", "alpha": 1, "big": 9_007_199_254_740_993_i64,
                                "ratio": 1.5, "whole": 2.0, "on": true,
                                "list": [1, "two", {"k": []}],
                                "nested": {"z": 1, "a": {"y": "x"}},
                                "text": "caf\u{e9}"
                            }
                        }}},
                        "revision": "2c73de8cad9369c3a6dd4f5b"
                    },
                    {
                        "key": "maker",
                        "definition": {"access": {"ephemeral": {
                            "provider": "container",
                            "config": {"image": "fedora:44", "limit": 4096},
                            "keep_failed": 2
                        }}},
                        "revision": "7e97ed5d91e0dad61fa53d1c"
                    }
                ],
                "operations": [{
                    "key": "G",
                    "definition": {"path": "/srv/g", "sources": {
                        "jira": "GUA",
                        "board": {
                            "provider": "github", "repo": "o/board", "zeta": "last", "alpha": 1,
                            "ratio": 1.5, "whole": 2.0, "on": true,
                            "labels": ["ai6:ready", "triage"],
                            "nested": {"z": 1, "a": {"y": "x"}},
                            "interval_secs": 120, "retakes": 2
                        }
                    }},
                    "revision": "0484686e05975648ca587dad"
                }],
                "effective": {"path": "/srv/g", "sources": {
                    "jira": "GUA",
                    "board": {
                        "provider": "github", "repo": "o/board", "zeta": "last", "alpha": 1,
                        "ratio": 1.5, "whole": 2.0, "on": true,
                        "labels": ["ai6:ready", "triage"],
                        "nested": {"z": 1, "a": {"y": "x"}},
                        "interval_secs": 120, "retakes": 2
                    }
                }},
                "origins": {
                    "path": "G",
                    "sources.board.alpha": "G", "sources.board.interval_secs": "G",
                    "sources.board.labels": "G", "sources.board.nested.a.y": "G",
                    "sources.board.nested.z": "G", "sources.board.on": "G",
                    "sources.board.provider": "G", "sources.board.ratio": "G",
                    "sources.board.repo": "G", "sources.board.retakes": "G",
                    "sources.board.whole": "G", "sources.board.zeta": "G",
                    "sources.jira": "G"
                }
            })
        );
        // The forms the routes serve are the ones the app ships, which a stale copy fails to match.
        let shipped: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../clients/outer-office/assets/record_forms.json"
        ))
        .unwrap();
        assert_eq!(form, shipped["theaters"]);
        assert_eq!(operation_form, shipped["operations"]);
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_apply_previews_the_exposure_it_leads_to() {
        let directory = crate::controls::tests::CaseDir::new();
        let (source, _) = sql_source(&directory);
        let roles = format!("{ROLES}{CONFIG_ROLES}{SECRET_ROLES}");
        let served = served_with_roster(&roles, Some(source)).await;
        with_sleepers(&served).await;
        let strict = json!(["proposals", "approvals", "cables", "secrets", "issues"]);
        async fn effective(served: &Served) -> serde_json::Value {
            let answer = call(
                served,
                &served.operator,
                reqwest::Method::GET,
                "roster/operation/G/effective",
                None,
            )
            .await;
            answer.json::<serde_json::Value>().await.unwrap()["exposure_restrictions"].clone()
        }
        assert_eq!(effective(&served).await, strict, "strict until configured");

        // A dry run says what an exposed Run would be held to, before and after.
        let overlay = |preset: &str| {
            json!({"dry_run": true, "replace": ["operations/G"], "records": [
                {"kind": "operations", "key": "G", "definition":
                    {"roster": ["007"], "exposure": {"preset": preset}}},
            ]})
        };
        let (status, answer) = post_apply(&served, overlay("strict-except-secrets")).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let shown = answer["records"][0]["exposure"].clone();
        assert_eq!(shown["before"], strict, "{answer}");
        let after = json!(["proposals", "approvals", "cables", "issues"]);
        assert_eq!(shown["after"], after, "{answer}");
        assert_eq!(effective(&served).await, strict, "a dry run stores nothing");

        // What it shows is what the roster then enforces.
        let mut stored = overlay("strict-except-secrets");
        stored["dry_run"] = json!(false);
        let (status, answer) = post_apply(&served, stored).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(effective(&served).await, shown["after"]);

        // A new Operation under it shows the exposure it inherits and nothing before it.
        let (status, answer) = post_apply(
            &served,
            json!({"dry_run": true, "records": [
                {"kind": "operations", "key": "H", "definition": {"parent": "G", "roster": ["007"]}},
                {"kind": "operations", "key": "J", "definition":
                    {"parent": "G", "roster": ["007"], "exposure": {"preset": "observe"}}},
            ]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let records = answer["records"].as_array().unwrap();
        let of = |key: &str| {
            records.iter().find(|record| record["key"] == key).unwrap()["exposure"].clone()
        };
        assert_eq!(of("H"), json!({"after": after}), "inherited from G");
        assert_eq!(of("J"), json!({"after": []}), "its own preset replaces it");
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_policies_write_is_live_at_the_next_revision() {
        use ai6::ConfigProvider;

        let directory = crate::controls::tests::CaseDir::new();
        let (source, _) = sql_source(&directory);
        let served = served_with_roster(POLICY_ROLES, Some(source.clone())).await;
        let pin = |confirm: &str| {
            call(
                &served,
                &served.operator,
                reqwest::Method::PUT,
                if confirm.is_empty() {
                    "roster/station/settings"
                } else {
                    "roster/station/settings?confirm=true"
                },
                Some(json!({"peers": {"pin": true}})),
            )
        };
        // Under the shipped `default` a PIN is reported, and a trust-root record waits for a person to confirm.
        let held: serde_json::Value = pin("").await.json().await.unwrap();
        assert_eq!(held["applied"], false, "{held}");
        assert_eq!(held["findings"][0]["response"], "report", "{held}");
        assert_eq!(pin("yes").await.status(), StatusCode::OK);

        let effective = |served: &Served| {
            let (base, token) = (served.base.clone(), served.operator.clone());
            async move {
                reqwest::Client::new()
                    .get(format!("{base}/v1/user/policies/effective"))
                    .bearer_auth(token)
                    .send()
                    .await
                    .unwrap()
                    .json::<serde_json::Value>()
                    .await
                    .unwrap()
            }
        };
        assert_eq!(effective(&served).await["policy"], "default");

        // A policy that refuses a PIN is refused while one is stored, and in force once there is
        // none, at the next write, with no restart.
        let held = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(lab_refusing_a_pin()),
        )
        .await;
        assert_eq!(held.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let unset = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/station/settings?confirm=true",
            Some(json!({"peers": {"pin": false}})),
        )
        .await;
        assert_eq!(unset.status(), StatusCode::OK);
        let revision = source.revision("").unwrap();
        let lab = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(lab_refusing_a_pin()),
        )
        .await;
        assert_eq!(lab.status(), StatusCode::OK);
        assert_ne!(source.revision("").unwrap(), revision);
        assert_eq!(effective(&served).await["policy"], "lab");
        assert_eq!(pin("yes").await.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // `open` holds no rules: the same write is stored, with nothing outside the policy.
        let open = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(json!({"use": "open"})),
        )
        .await;
        assert_eq!(open.status(), StatusCode::OK);
        assert_eq!(effective(&served).await["policy"], "open");
        let stored: serde_json::Value = pin("").await.json().await.unwrap();
        assert!(stored["revision"].is_string(), "{stored}");
        assert!(stored.get("findings").is_none(), "{stored}");
    }
}
