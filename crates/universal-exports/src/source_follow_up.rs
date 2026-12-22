//! Follow-up work on a Source item whose Mission was deleted, asked of the gateway by a person.
//!
//! Making that Mission is making a Mission in the Operation, so the route needs `mission.create`
//! on it, as every route that admits work does, and the Registry audits it as
//! `mission.followed_up` under the person's name before anything is queued. The deleted Mission's
//! key stays retired: the follow-up is a Mission of its own under a new key.

use ai6::directorates::registry::reports::ReportFiler;
use ai6::directorates::registry::source_items::{self, FollowUpError};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Serialize;

use crate::{
    ApiError, Gateway, authorize_operation_action, bearer, ensure_operation_registered,
    resolve_user,
};

/// The station name a Mission queued by the gateway is filed under.
const FILED_BY: &str = "universal-exports";

/// What a follow-up answers: the Mission it queued.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FollowedUp {
    /// The Operation.
    pub operation_id: String,
    /// The item's Report, as the route was given it.
    pub report_id: String,
    /// The new Mission's key; the deleted Mission's is never filed again.
    pub mission_id: String,
}

fn valid_report(id: &str) -> Result<(), ApiError> {
    if id.is_empty()
        || id.len() > 128
        || id
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\'))
    {
        return Err(ApiError::bad_request());
    }
    Ok(())
}

/// `POST /v1/user/operations/{operation_id}/source-items/{report_id}/follow-up`: queues follow-up
/// work on the item whose Report is `report_id`, as a Mission of its own. Needs `mission.create`
/// on the Operation. `404` for no such item; `409` when the item has no Mission, or its Mission
/// is not deleted (reopen it instead).
pub(crate) async fn follow_up(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, report_id)): Path<(String, String)>,
) -> Result<Json<FollowedUp>, ApiError> {
    valid_report(&report_id)?;
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation =
        ai6_diptel::OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person.clone(), &operation, "mission.create").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation).await?;
    let (operation_key, report_key, by) = (
        operation.to_string(),
        report_id.clone(),
        crate::actor_of(&person),
    );
    let made = tokio::task::spawn_blocking(move || {
        let report = match source_items::item_report(registry.as_ref(), &operation_key, &report_key)
        {
            Ok(report) => report,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ApiError::not_found());
            }
            Err(_) => return Err(ApiError::internal()),
        };
        let (ReportFiler::Source { source, .. }, Some(item)) = (&report.filer, &report.item) else {
            return Err(ApiError::not_found());
        };
        source_items::follow_up_retired(
            registry.as_ref(),
            FILED_BY,
            (operation_key.as_str(), source.as_str()),
            item,
            &by,
        )
        .map_err(|error| match error {
            FollowUpError::NoMission(_) | FollowUpError::NotRetired { .. } => {
                ApiError::refused(StatusCode::CONFLICT, error.to_string())
            }
            _ => ApiError::internal(),
        })
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(Json(FollowedUp {
        operation_id: operation.to_string(),
        report_id,
        mission_id: made,
    }))
}
