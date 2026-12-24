//! `DELETE /v1/user/stations/{station_id}`: forgets a Station that has gone dark, so a
//! decommissioned Station does not pin its charge record for ever.

use std::io;
use std::time::Duration;

use axum::extract::{Path as RoutePath, State};
use axum::http::HeaderMap;
use uuid::Uuid;

use super::*;

/// Forgets the check-in record of a Station not heard from within `[registry.limits.stations]
/// gone_dark_after`; its settings and charge records are left (the charge record may be removed
/// once the Station is forgotten, since the write boundary counts only Stations the Registry
/// knows). Needs `station.configure` on the Station; audited as `station.forget` before the
/// record goes. 204 when forgotten; 404 when there is no such Station; 409 while it is not dark.
/// A Station that checks in again is known again.
pub(crate) async fn forget(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    RoutePath(station_id): RoutePath<String>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        format!("station:{station_id}"),
        "station.configure",
    )
    .await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let at = unix_timestamp()?;
    let audit = ai6::AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "station.forget".to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station_id}")),
        target: station_id.clone(),
        at,
    };
    let outcome = tokio::task::spawn_blocking(move || -> io::Result<Forgotten> {
        let dark: Duration = registry.limits().stations.gone_dark_after.0;
        let Some(record) = registry
            .stations(Duration::MAX)?
            .into_iter()
            .find(|record| record.station() == station_id)
        else {
            return Ok(Forgotten::Unknown);
        };
        if at - record.seen() <= dark.as_secs_f64() {
            return Ok(Forgotten::Live);
        }
        registry.record_audit(&audit)?;
        Ok(if registry.forget_station(&station_id)? {
            Forgotten::Gone
        } else {
            Forgotten::Unknown
        })
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    match outcome {
        Forgotten::Gone => Ok(StatusCode::NO_CONTENT),
        Forgotten::Unknown => Err(ApiError::not_found()),
        Forgotten::Live => Err(ApiError::refused(
            StatusCode::CONFLICT,
            "the Station checked in recently; only a dark Station is forgotten".to_owned(),
        )),
    }
}

/// What forgetting a Station came to.
enum Forgotten {
    Gone,
    Unknown,
    Live,
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ai6::directorates::registry::backend::*;
    use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};
    use reqwest::{Method, StatusCode};
    use serde_json::json;

    use crate::controls::tests::{Served, served_with_roster};

    const ROLES: &str = r#"
        [role.stations]
        actions = ["station.configure"]

        [[rule]]
        subject = "person:operator-007"
        scope = "station:dark"
        role = "stations"

        [[rule]]
        subject = "person:operator-007"
        scope = "station:worker"
        role = "stations"

        [role.config-managers]
        actions = ["config.read", "config.manage"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:charge"
        role = "config-managers"
    "#;

    async fn send(served: &Served, method: Method, path: &str) -> reqwest::Response {
        reqwest::Client::new()
            .request(method, format!("{}/v1/user/{path}", served.base))
            .bearer_auth(&served.operator)
            .send()
            .await
            .unwrap()
    }

    /// A check-in of `id` last heard at the epoch, which is dark whatever the window.
    fn dark(served: &Served, id: &str) {
        let directory = served.directory.path().join("stations");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join(format!("{id}.json")),
            json!({"station": id, "seen": 1.0}).to_string(),
        )
        .unwrap();
    }

    fn known(served: &Served) -> Vec<String> {
        served
            .registry
            .stations(std::time::Duration::MAX)
            .unwrap()
            .iter()
            .map(|record| record.station().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn a_dark_station_is_forgotten_and_then_its_charge_may_be_removed() {
        let config = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", config.path().join("config.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let global = ConfigScope::Global;
        source
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &crate::rec(json!({"handler": "mock-agent", "clearance": "00"})),
            )
            .unwrap();
        for scope in ["m", "station:hq", "station:worker", "station:dark"] {
            source
                .put(
                    ConfigRecord::Charge,
                    &global,
                    scope,
                    &crate::rec(json!({"agent": "007"})),
                )
                .unwrap();
        }
        let served = served_with_roster(ROLES, Some(source.clone())).await;
        dark(&served, "dark");
        assert!(known(&served).contains(&"dark".to_owned()));

        let held = send(&served, Method::DELETE, "roster/charges/station:dark").await;
        assert_eq!(
            held.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "a known Station keeps its charge"
        );
        let body: serde_json::Value = held.json().await.unwrap();
        assert!(
            body["refused"].as_str().unwrap().contains("station:dark"),
            "{body}"
        );

        let forgotten = send(&served, Method::DELETE, "stations/dark").await;
        assert_eq!(forgotten.status(), StatusCode::NO_CONTENT);
        assert!(!known(&served).contains(&"dark".to_owned()));
        let audits: Vec<_> = served
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == "station.forget")
            .collect();
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].resource.as_deref(), Some("station:dark"));
        assert_eq!(
            send(&served, Method::DELETE, "stations/dark")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );

        let removed = send(&served, Method::DELETE, "roster/charges/station:dark").await;
        assert_eq!(removed.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_live_station_is_not_forgotten() {
        let served = served_with_roster(ROLES, None).await;
        let live = send(&served, Method::DELETE, "stations/worker").await;
        assert_eq!(live.status(), StatusCode::CONFLICT);
        assert!(known(&served).contains(&"worker".to_owned()));
        assert!(
            served
                .registry
                .list_audit(100)
                .unwrap()
                .iter()
                .all(|record| record.action != "station.forget"),
            "a refusal forgets and audits nothing"
        );
        let unauthorized = send(&served, Method::DELETE, "stations/hq").await;
        assert_eq!(unauthorized.status(), StatusCode::FORBIDDEN);
    }
}
