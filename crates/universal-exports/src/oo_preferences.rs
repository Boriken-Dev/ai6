//! The signed-in person's Outer Office settings. Account administrators can name another
//! person explicitly. API keys carry narrower grants and cannot use this sign-in surface.

use ai6::directorates::registry::oo_preferences::OoPreferences;
use ai6::wire::OpaqueJson;
use ai6::{CONFIG_ACCOUNTS, Person};
use axum::Json;
use axum::extract::{Query, State};
use axum::http::{
    HeaderMap, StatusCode,
    header::{CACHE_CONTROL, ETAG, IF_MATCH},
};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{ApiError, Gateway, authorize_resource_action, bearer, resolve_signed_in, roster};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    person_id: Option<String>,
}

async fn owner(
    gateway: &Gateway,
    headers: &HeaderMap,
    target: Target,
) -> Result<(Person, String), ApiError> {
    let actor = resolve_signed_in(gateway, bearer(headers)?).await?;
    let owner = target.person_id.unwrap_or_else(|| actor.id.clone());
    if owner != actor.id {
        authorize_resource_action(
            gateway,
            actor.clone(),
            CONFIG_ACCOUNTS.to_owned(),
            "account.manage",
        )
        .await?;
        if owner.trim().is_empty()
            || owner.chars().any(char::is_control)
            || !gateway
                .config
                .unex()
                .text
                .access_name_bytes
                .allows(owner.len())
        {
            return Err(ApiError::invalid("name a person ID".to_owned()));
        }
    }
    Ok((actor, owner))
}

/// What both routes answer: the person's settings, `null` before they saved any.
#[derive(Serialize)]
struct Saved {
    /// The `[oo]` keys the person set, as they set them: a definition [`OoPreferences`] checks
    /// against the deployment's settings and keeps whole so new settings take their defaults.
    settings: Option<OpaqueJson>,
}

fn version(settings: Option<&OpaqueJson>) -> String {
    let text = settings
        .map(OpaqueJson::canonical)
        .unwrap_or_else(|| "null".to_owned());
    let digest: String = data_encoding::HEXLOWER.encode(&Sha256::digest(text.as_bytes()));
    format!("\"{digest}\"")
}

fn response(preferences: Option<OoPreferences>) -> Response {
    let settings = preferences.map(OoPreferences::into_json);
    let etag = version(settings.as_ref());
    (
        [(CACHE_CONTROL, "no-store".to_owned()), (ETAG, etag)],
        Json(Saved { settings }),
    )
        .into_response()
}

pub(crate) async fn read(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(target): Query<Target>,
) -> Result<Response, ApiError> {
    let (_, owner) = owner(&gateway, &headers, target).await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let preferences = tokio::task::spawn_blocking(move || {
        let preferences = registry.oo_preferences(&owner)?;
        if let Some(moved) = preferences.as_ref().filter(|read| read.moved()) {
            // The read stands without it: the next one, or the person's next save, writes it.
            let _ = registry.compare_oo_preferences(&owner, Some(moved), moved);
        }
        Ok::<_, std::io::Error>(preferences)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    Ok(response(preferences))
}

pub(crate) async fn write(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(target): Query<Target>,
    Json(definition): Json<OpaqueJson>,
) -> Result<Response, ApiError> {
    let (actor, owner) = owner(&gateway, &headers, target).await?;
    let preferences = OoPreferences::from_json(definition).map_err(ApiError::invalid)?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let expected = headers
        .get(IF_MATCH)
        .map(|header| header.to_str().map(str::to_owned))
        .transpose()
        .map_err(|_| ApiError::bad_request())?;
    roster::audit(
        &gateway,
        &actor,
        CONFIG_ACCOUNTS,
        "oo_preferences.write_requested",
        &owner,
    )
    .await?;
    let saved = tokio::task::spawn_blocking(move || {
        if let Some(expected) = expected {
            let current = registry.oo_preferences(&owner)?;
            let definition = current.clone().map(OoPreferences::into_json);
            if version(definition.as_ref()) != expected
                || !registry.compare_oo_preferences(&owner, current.as_ref(), &preferences)?
            {
                return Ok(None);
            }
        } else {
            registry.put_oo_preferences(&owner, &preferences)?;
        }
        Ok::<_, std::io::Error>(Some(preferences))
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    saved.map(|saved| response(Some(saved))).ok_or_else(|| {
        ApiError::refused(
            StatusCode::PRECONDITION_FAILED,
            "Outer Office settings changed; read them again".to_owned(),
        )
    })
}
