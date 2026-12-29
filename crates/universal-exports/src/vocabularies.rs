//! The word lists and the catalog of views Outer Office draws with, read by any signed-in person:
//! they say what this gateway knows and nothing of what it holds.

use ai6::wire::vocabularies::{VocabularySchema, vocabularies, vocabulary};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use axum::response::IntoResponse;

use crate::moneypenny::views::AI6_CATALOG_JSON;
use crate::{ApiError, Gateway, bearer, resolve_user};

/// `GET /v1/user/schemas`: every vocabulary, an object schema with a property for each.
pub(crate) async fn list(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<VocabularySchema>, ApiError> {
    resolve_user(&gateway, bearer(&headers)?).await?;
    vocabularies().map(Json).map_err(|_| ApiError::internal())
}

/// `GET /v1/user/schemas/{name}`: one vocabulary, an enum schema with a label for each word that
/// has one.
pub(crate) async fn show(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Json<VocabularySchema>, ApiError> {
    resolve_user(&gateway, bearer(&headers)?).await?;
    vocabulary(&name)
        .map_err(|_| ApiError::internal())?
        .map(Json)
        .ok_or_else(ApiError::not_found)
}

/// `GET /v1/user/view-catalog`: the A2UI catalog a view is checked against.
pub(crate) async fn view_catalog(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    resolve_user(&gateway, bearer(&headers)?).await?;
    Ok(([(CONTENT_TYPE, "application/json")], AI6_CATALOG_JSON))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use serde_json::Value;

    use crate::controls::tests::{Served, served};

    async fn get(served: &Served, token: &str, path: &str) -> (StatusCode, Value) {
        let answered = reqwest::Client::new()
            .get(format!("{}/v1/user/{path}", served.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let status = answered.status();
        (status, answered.json().await.unwrap_or_default())
    }

    #[tokio::test]
    async fn a_signed_in_person_reads_the_vocabularies_together_and_one_by_one() {
        let served = served().await;
        let (status, all) = get(&served, &served.viewer, "schemas").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            all["properties"]["operation_actions"]["enum"],
            serde_json::json!(ai6::OPERATION_ACTIONS)
        );
        for (name, schema) in all["properties"].as_object().unwrap() {
            let (status, one) = get(&served, &served.viewer, &format!("schemas/{name}")).await;
            assert_eq!(status, StatusCode::OK, "{name}");
            assert_eq!(one, *schema, "{name}");
        }
        let (status, _) = get(&served, &served.viewer, "schemas/nothing").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_catalog_is_served_as_the_gateway_checks_views_against_it() {
        let served = served().await;
        let (status, catalog) = get(&served, &served.viewer, "view-catalog").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(catalog["catalogId"], crate::moneypenny::views::CATALOG_ID);
        assert!(catalog["components"]["Ai6View"].is_object());
    }

    #[tokio::test]
    async fn nobody_reads_them_without_signing_in() {
        let served = served().await;
        for path in ["schemas", "schemas/actions", "view-catalog"] {
            let (status, _) = get(&served, "nobody", path).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
        }
    }

    /// The states the app marks are those the gateway raises for the person.
    #[test]
    fn the_attention_states_are_those_a_run_is_raised_for() {
        let served = |name| {
            serde_json::to_value(ai6::wire::vocabularies::vocabulary(name).unwrap()).unwrap()
        };
        let marked = served("attention_states");
        for state in served("mission_states")["enum"].as_array().unwrap() {
            let raised = crate::attention::run_attention(state.as_str(), None).is_some();
            // A failed Run is raised too, and has ended.
            let ended = served("ended_states")["enum"]
                .as_array()
                .unwrap()
                .contains(state);
            assert_eq!(
                marked["enum"].as_array().unwrap().contains(state),
                raised && !ended,
                "{state}"
            );
        }
    }
}
