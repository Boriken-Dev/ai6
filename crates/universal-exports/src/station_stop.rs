//! `PUT` and `DELETE /v1/user/stations/{station_id}/stopped`: a person or a deploy turns a Station
//! off, for a reason and for a time or until it is turned on, or turns it on. One that is off takes
//! no new Mission, and nobody is woken for its silence.
//!
//! It needs `station.configure` on the Station (the permission that already governs its
//! configuration) and is audited before it is done (`station.stop`, `station.stop.clear`). The board
//! shows it wherever the Station is.

use std::io;
use std::time::Duration;

use ai6::wire::{StationStopRequest, StationStopped};
use axum::Json;
use axum::extract::{Path as RoutePath, State};
use axum::http::HeaderMap;
use uuid::Uuid;

use super::*;

/// `PUT /v1/user/stations/{station_id}/stopped`: turns the Station off for `seconds`, or until it
/// is turned on when absent, in place of what was said before. 200 with what was kept; 404 for a
/// Station the Registry does not know; 422 for a time of nothing or a reason that is empty or too
/// long.
pub(crate) async fn stop(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    RoutePath(station_id): RoutePath<String>,
    Json(request): Json<StationStopRequest>,
) -> Result<Json<StationStopped>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        format!("station:{station_id}"),
        "station.configure",
    )
    .await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let by = crate::actor_of(&person);
    let at = unix_timestamp()?;
    let outcome = tokio::task::spawn_blocking(move || -> io::Result<Stopped> {
        let limits = registry.limits();
        let length = request.seconds.map(Duration::from_secs);
        if !registry
            .stations(Duration::MAX)?
            .iter()
            .any(|record| record.station() == station_id)
        {
            return Ok(Stopped::Unknown);
        }
        // The call is judged before it is audited: a refusal sets nothing and is not a stop.
        if let Err(error) = ai6::directorates::registry::stops::check_call(
            &station_id,
            length,
            &request.reason,
            &by,
            &limits.stations,
        ) {
            return Ok(Stopped::Refused(error.to_string()));
        }
        registry.record_audit(&ai6::AuditRecord {
            id: Uuid::new_v4().to_string(),
            actor: by.clone(),
            action: "station.stop".to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{station_id}")),
            target: ai6::directorates::registry::stops::audit_target(
                &station_id,
                length,
                &request.reason,
            ),
            at,
        })?;
        match registry.stop_station(&station_id, length, &request.reason, &by) {
            Ok(stop) => Ok(Stopped::Set(stop.into())),
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                Ok(Stopped::Refused(error.to_string()))
            }
            Err(error) => Err(error),
        }
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    match outcome {
        Stopped::Set(stopped) => Ok(Json(stopped)),
        Stopped::Unknown => Err(ApiError::not_found()),
        Stopped::Refused(why) => Err(ApiError::refused(StatusCode::UNPROCESSABLE_ENTITY, why)),
    }
}

/// `DELETE /v1/user/stations/{station_id}/stopped`: turns the Station on. 200 with what was said
/// when it was turned off; 404 for one that is on.
pub(crate) async fn resume(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    RoutePath(station_id): RoutePath<String>,
) -> Result<Json<StationStopped>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        format!("station:{station_id}"),
        "station.configure",
    )
    .await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let by = crate::actor_of(&person);
    let at = unix_timestamp()?;
    let ended = tokio::task::spawn_blocking(move || -> io::Result<Option<StationStopped>> {
        if registry.station_stop(&station_id)?.is_none() {
            return Ok(None);
        }
        registry.record_audit(&ai6::AuditRecord {
            id: Uuid::new_v4().to_string(),
            actor: by,
            action: "station.stop.clear".to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{station_id}")),
            target: station_id.clone(),
            at,
        })?;
        Ok(registry.resume_station(&station_id)?.map(Into::into))
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    ended.map(Json).ok_or_else(ApiError::not_found)
}

/// What a call for a mark came to.
enum Stopped {
    Set(StationStopped),
    Unknown,
    Refused(String),
}

#[cfg(test)]
mod tests {
    use ai6::directorates::registry::backend::*;
    use ai6::wire::StationBoard;
    use reqwest::{Method, StatusCode};
    use serde_json::json;

    use crate::controls::tests::{Served, served_with_roster};

    const ROLES: &str = r#"
        [role.stations]
        actions = ["station.configure", "station.read"]

        [[rule]]
        subject = "person:operator-007"
        scope = "station:worker"
        role = "stations"

        [role.readers]
        actions = ["station.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "station:worker"
        role = "readers"
    "#;

    async fn send(
        served: &Served,
        token: &str,
        method: Method,
        station: &str,
        body: Option<serde_json::Value>,
    ) -> reqwest::Response {
        let mut request = reqwest::Client::new()
            .request(
                method,
                format!("{}/v1/user/stations/{station}/stopped", served.base),
            )
            .bearer_auth(token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        request.send().await.unwrap()
    }

    async fn board(served: &Served, token: &str) -> StationBoard {
        reqwest::Client::new()
            .get(format!("{}/v1/stations", served.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    fn audited(served: &Served, action: &str) -> Vec<ai6::AuditRecord> {
        served
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == action)
            .collect()
    }

    #[tokio::test]
    async fn a_station_is_turned_off_shown_on_the_board_audited_and_turned_on() {
        let served = served_with_roster(ROLES, None).await;
        let set = send(
            &served,
            &served.operator,
            Method::PUT,
            "worker",
            Some(json!({"seconds": 600, "reason": "deploy 20261224a"})),
        )
        .await;
        assert_eq!(set.status(), StatusCode::OK);
        let stopped: ai6::wire::StationStopped = set.json().await.unwrap();
        assert!((stopped.until.unwrap() - stopped.at - 600.0).abs() < 0.01);
        assert_eq!(stopped.reason, "deploy 20261224a");

        // Everyone who sees the Station sees why it is quiet, the viewer too.
        for token in [&served.operator, &served.viewer] {
            let shown = board(&served, token).await;
            let station = shown
                .stations
                .iter()
                .find(|station| station.station_id == "worker")
                .unwrap();
            let mark = station.stopped.as_ref().expect("the mark is on the board");
            assert!(
                mark.line().contains("by operator-007: deploy 20261224a"),
                "{}",
                mark.line()
            );
        }
        let audits = audited(&served, "station.stop");
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].resource.as_deref(), Some("station:worker"));
        assert!(audits[0].target.contains("600s"), "{}", audits[0].target);

        // With no time named it is off until it is turned on.
        let open = send(
            &served,
            &served.operator,
            Method::PUT,
            "worker",
            Some(json!({"reason": "again"})),
        )
        .await;
        let open: ai6::wire::StationStopped = open.json().await.unwrap();
        assert_eq!(open.until, None);
        assert!(open.line().starts_with("off since "), "{}", open.line());

        assert_eq!(
            send(&served, &served.operator, Method::DELETE, "worker", None)
                .await
                .status(),
            StatusCode::OK
        );
        assert_eq!(audited(&served, "station.stop.clear").len(), 1);
        let shown = board(&served, &served.operator).await;
        assert!(
            shown
                .stations
                .iter()
                .all(|station| station.stopped.is_none())
        );
        assert_eq!(
            send(&served, &served.operator, Method::DELETE, "worker", None)
                .await
                .status(),
            StatusCode::NOT_FOUND,
            "nothing to end"
        );
    }

    #[tokio::test]
    async fn a_time_of_nothing_or_no_reason_is_refused_and_sets_and_audits_nothing() {
        let served = served_with_roster(ROLES, None).await;
        let refused = send(
            &served,
            &served.operator,
            Method::PUT,
            "worker",
            Some(json!({"seconds": 0, "reason": "no time"})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(served.registry.station_stops().unwrap().is_empty());
        assert!(audited(&served, "station.stop").is_empty());
        let empty = send(
            &served,
            &served.operator,
            Method::PUT,
            "worker",
            Some(json!({"seconds": 60, "reason": "  "})),
        )
        .await;
        assert_eq!(empty.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(served.registry.station_stops().unwrap().is_empty());
        assert!(audited(&served, "station.stop").is_empty());
    }

    #[tokio::test]
    async fn without_the_permission_nobody_marks_or_ends_a_station() {
        let served = served_with_roster(ROLES, None).await;
        let body = || Some(json!({"seconds": 60, "reason": "no"}));
        // The viewer reads the Station and may not configure it; the operator may not configure hq.
        for (token, station) in [(&served.viewer, "worker"), (&served.operator, "hq")] {
            let put = send(&served, token, Method::PUT, station, body()).await;
            assert_eq!(put.status(), StatusCode::FORBIDDEN, "{station}");
        }
        assert!(served.registry.station_stops().unwrap().is_empty());
        assert!(audited(&served, "station.stop").is_empty());
        // And one that holds it may, then the others cannot end it.
        send(&served, &served.operator, Method::PUT, "worker", body()).await;
        let delete = send(&served, &served.viewer, Method::DELETE, "worker", None).await;
        assert_eq!(delete.status(), StatusCode::FORBIDDEN);
        assert_eq!(served.registry.station_stops().unwrap().len(), 1);
        let unknown = send(&served, &served.operator, Method::PUT, "nowhere", body()).await;
        assert_ne!(unknown.status(), StatusCode::OK);
    }
}
