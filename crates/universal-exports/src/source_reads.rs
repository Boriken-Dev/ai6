//! Live reads of an Operation's trackers. The gateway holds no tracker token: a read waits in the
//! Registry until the Headquarters Station takes it (`GET /v1/station/source-reads/next`, at any
//! gateway) and answers it through the Operation's own providers (`POST
//! /v1/station/source-reads/{id}/result`, at any gateway), so the person's request and the
//! Station's poll need not meet at one gateway.
//!
//! Reading needs `mission.read` on the Operation. Titles, bodies and comments are the tracker's
//! text, written by anyone who can write there: untrusted.

use std::sync::Arc;
use std::time::Duration;

use crate::relay::{MailBody, Relay, RelayError, Waiting};
use crate::station_auth::StationCaller;
use crate::{ApiError, Gateway, authorize_operation_action, bearer, resolve_user, unix_timestamp};
use ai6::directorates::registry::mission_issues::LinkState;
use ai6::wire::refusal::Refusal;
use ai6::{SourceRead, SourceReadAnswer, SourceReadComment, SourceReadItem};
use ai6_diptel::OperationId;
use axum::Json;
use axum::body::Body;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

/// The post the Headquarters Station takes reads from, on whichever gateway it asks.
const POST: &str = "source-reads:";

/// The kind of mail a read is, and the kind its answer is.
const READ_KIND: &str = "source_read";
const ANSWER_KIND: &str = "source_read_answer";

/// The reads this gateway has sent and waits for. A read waits in the Registry, in the post of
/// the Headquarters Station, until that Station takes it at any gateway; its answer comes back
/// the same way.
#[derive(Default)]
pub(crate) struct SourceReads {
    waiting: Waiting,
}

impl SourceReads {
    /// Mails `read` and waits up to `wait` for its answer; `None` when too many reads wait (here,
    /// or in the Station's post) or nothing answered in time.
    async fn ask(
        &self,
        relay: &Arc<Relay>,
        read: SourceRead,
        most: ai6::Limit,
        wait: Duration,
    ) -> Option<SourceReadAnswer> {
        let _slot = self.waiting.admit(most)?;
        let id = read.id.clone();
        let body = MailBody::SourceRead { read };
        match relay
            .ask_as(&id, POST, &body, most.or_max(), &[ANSWER_KIND], wait)
            .await
        {
            Ok(MailBody::SourceReadAnswer { answer }) => Some(answer),
            Ok(_) => None,
            Err(RelayError::Timeout | RelayError::Full) => None,
            Err(error) => {
                tracing::warn!("a tracker read cannot be mailed: {error}");
                None
            }
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct ItemQuery {
    tracker: String,
    item: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct ItemsQuery {
    tracker: Option<String>,
    query: Option<String>,
}

/// The Operation `operation_id` once `headers`' person holds `mission.read` there.
async fn reader(
    gateway: &Gateway,
    headers: &HeaderMap,
    operation_id: String,
) -> Result<OperationId, ApiError> {
    let person = resolve_user(gateway, bearer(headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(gateway, person, &operation, "mission.read").await?;
    Ok(operation)
}

/// Asks the Headquarters Station for `read` and answers the caller with what it found.
async fn relayed(gateway: &Gateway, read: SourceRead) -> Result<SourceReadAnswer, Box<Response>> {
    let limits = crate::moneypenny::gateway_limits(gateway);
    let Some(relay) = gateway.relay() else {
        return Err(Box::new(
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(Refusal {
                    error: Some(
                        "this gateway has no Registry to relay tracker reads through".to_owned(),
                    ),
                }),
            )
                .into_response(),
        ));
    };
    let answer = gateway
        .source_reads
        .ask(relay, read, limits.source_reads, limits.source_wait.0)
        .await;
    let Some(answer) = answer else {
        return Err(Box::new(
            (
                StatusCode::GATEWAY_TIMEOUT,
                Json(Refusal {
                    error: Some(
                        "the Headquarters Station did not answer the tracker read in time"
                            .to_owned(),
                    ),
                }),
            )
                .into_response(),
        ));
    };
    if answer.item.is_none()
        && answer.items.is_empty()
        && let Some(error) = &answer.error
    {
        return Err(Box::new(
            (
                StatusCode::BAD_GATEWAY,
                Json(Refusal {
                    error: Some(error.clone()),
                }),
            )
                .into_response(),
        ));
    }
    Ok(answer)
}

/// A new read of Operation `operation`.
fn read_of(gateway: &Gateway, operation: &OperationId) -> SourceRead {
    let limits = crate::moneypenny::gateway_limits(gateway);
    let bound = |limit: ai6::Limit| u32::try_from(limit.or_max()).unwrap_or(u32::MAX);
    SourceRead {
        id: uuid::Uuid::new_v4().to_string(),
        operation: operation.to_string(),
        tracker: None,
        item: None,
        query: None,
        comments: bound(limits.source_comments),
        items: bound(limits.source_items),
        boards: false,
    }
}

/// The boards the providers of `operation`'s Sources name, asked of the Headquarters Station
/// (the providers are loaded there). None when no Station holds the lease, none answers in
/// time or a provider names none: a document then lists no board, and says nothing is wrong.
pub(crate) async fn boards(gateway: &Gateway, operation: &str) -> Vec<ai6::SourceBoard> {
    let Some(registry) = gateway.registry.clone() else {
        return Vec::new();
    };
    let elected = tokio::task::spawn_blocking(move || registry.headquarters())
        .await
        .ok()
        .and_then(Result::ok)
        .flatten();
    if elected.is_none() {
        return Vec::new();
    }
    let Some(relay) = gateway.relay() else {
        return Vec::new();
    };
    let limits = crate::moneypenny::gateway_limits(gateway);
    let read = SourceRead {
        id: uuid::Uuid::new_v4().to_string(),
        operation: operation.to_owned(),
        tracker: None,
        item: None,
        query: None,
        comments: 0,
        items: 0,
        boards: true,
    };
    gateway
        .source_reads
        .ask(
            relay,
            read,
            limits.source_reads,
            gateway.config.unex().text.document_board_wait.0,
        )
        .await
        .map(|answer| answer.boards)
        .unwrap_or_default()
}

/// What `source-item` answers.
#[derive(Serialize)]
struct ItemReply<'a> {
    item: &'a Option<SourceReadItem>,
    comments: &'a [SourceReadComment],
    missions: &'a [String],
    error: &'a Option<String>,
}

/// What `source-items` answers.
#[derive(Serialize)]
struct ItemsReply<'a> {
    items: &'a [SourceReadItem],
    error: &'a Option<String>,
}

/// `GET /v1/user/operations/{operation_id}/source-item?tracker=&item=`: one item of the
/// Operation's trackers as it is now, `{item, comments, missions, error?}`: its title, state,
/// labels and assignees, its latest comments with their authors' roles and dates, and the
/// Missions linked to it. Needs `mission.read`.
pub(crate) async fn item(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
    Query(query): Query<ItemQuery>,
) -> Result<Response, ApiError> {
    let operation = reader(&gateway, &headers, operation_id).await?;
    let mut read = read_of(&gateway, &operation);
    read.tracker = Some(query.tracker.clone());
    read.item = Some(query.item.clone());
    let answer = match relayed(&gateway, read).await {
        Ok(answer) => answer,
        Err(response) => return Ok(*response),
    };
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let (operation_key, tracker, wanted) = (operation.to_string(), query.tracker, query.item);
    let missions: Vec<String> = tokio::task::spawn_blocking(move || {
        registry.active_issue_links().map(|links| {
            let mut missions: Vec<String> = links
                .into_iter()
                .filter(|link| {
                    link.operation == operation_key
                        && link.tracker == tracker
                        && link.item == wanted
                        && link.state == LinkState::Active
                })
                .map(|link| link.mission_id)
                .collect();
            missions.sort();
            missions.dedup();
            missions
        })
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    Ok(Json(ItemReply {
        item: &answer.item,
        comments: &answer.comments,
        missions: &missions,
        error: &answer.error,
    })
    .into_response())
}

/// `GET /v1/user/operations/{operation_id}/source-items?tracker=&query=`: the items the
/// Operation's sources find now, `{items, error?}`, those whose title holds `query` when given.
/// Needs `mission.read`.
pub(crate) async fn items(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
    Query(query): Query<ItemsQuery>,
) -> Result<Response, ApiError> {
    let operation = reader(&gateway, &headers, operation_id).await?;
    let mut read = read_of(&gateway, &operation);
    read.tracker = query.tracker;
    read.query = query.query;
    Ok(match relayed(&gateway, read).await {
        Ok(answer) => Json(ItemsReply {
            items: &answer.items,
            error: &answer.error,
        })
        .into_response(),
        Err(response) => *response,
    })
}

#[derive(Deserialize)]
pub(crate) struct StationQuery {
    wait_ms: Option<u64>,
}

/// The remaining Headquarters lease for a certified caller, or no cap for the shared token.
async fn headquarters_remaining(
    gateway: &Gateway,
    caller: &StationCaller,
    route: &str,
) -> Result<Option<Duration>, ApiError> {
    let StationCaller::Station { id, .. } = caller else {
        return Ok(None);
    };
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let id = id.clone();
    let remaining = tokio::task::spawn_blocking(move || {
        let now = unix_timestamp()?;
        let lease = crate::controls::current_headquarters(registry.as_ref(), now)
            .map_err(|_| ApiError::internal())?;
        Ok::<_, ApiError>(
            lease
                .filter(|lease| lease.station() == id)
                .and_then(|lease| Duration::try_from_secs_f64(lease.expires() - now).ok()),
        )
    })
    .await
    .map_err(|_| ApiError::internal())??;
    remaining.map(Some).ok_or_else(|| {
        ApiError::refused(
            StatusCode::FORBIDDEN,
            format!("{route} requires the Headquarters lease"),
        )
    })
}

/// `GET /v1/station/source-reads/next?station=&wait_ms=`: the oldest read waiting, `204` when
/// none comes within `wait_ms`, held to `[assistant.gateway] max_wait`.
pub(crate) async fn next(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Query(query): Query<StationQuery>,
) -> Result<Response, ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(|_| ApiError::unauthorized())?;
    const ROUTE: &str = "GET /v1/station/source-reads/next";
    let most = crate::moneypenny::gateway_limits(&gateway).max_wait.0;
    let wait = Duration::from_millis(query.wait_ms.unwrap_or_default()).min(most);
    let remaining = headquarters_remaining(&gateway, &caller, ROUTE).await?;
    let relay = gateway.relay().ok_or_else(ApiError::unavailable)?;
    // Only the reads of this post: what else comes to be left there is for its own taker.
    let taken = match remaining {
        Some(remaining) => match tokio::time::timeout(
            remaining,
            relay.take(POST, &[READ_KIND], remaining.min(wait)),
        )
        .await
        {
            Ok(taken) => taken,
            Err(_) => return Ok(StatusCode::NO_CONTENT.into_response()),
        },
        None => relay.take(POST, &[READ_KIND], wait).await,
    }
    .map_err(|error| {
        tracing::warn!("a tracker read cannot be taken: {error}");
        ApiError::unavailable()
    })?;
    Ok(match taken.map(|delivered| delivered.body) {
        Some(MailBody::SourceRead { read }) => {
            headquarters_remaining(&gateway, &caller, ROUTE).await?;
            Json(read).into_response()
        }
        _ => StatusCode::NO_CONTENT.into_response(),
    })
}

/// `POST /v1/station/source-reads/{id}/result?station=`: the Station's answer to read `id`,
/// held to `[assistant.gateway] source_answer_bytes`. Returns `204` even when the asker stopped waiting.
pub(crate) async fn result(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path(id): Path<String>,
    body: Body,
) -> Result<StatusCode, ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(|_| ApiError::unauthorized())?;
    const ROUTE: &str = "POST /v1/station/source-reads/{id}/result";
    let started = tokio::time::Instant::now();
    let remaining = headquarters_remaining(&gateway, &caller, ROUTE).await?;
    let most = crate::moneypenny::gateway_limits(&gateway).source_answer_bytes;
    let bytes = axum::body::to_bytes(body, most.or_max())
        .await
        .map_err(|_| ApiError::payload_too_large())?;
    let answer: SourceReadAnswer =
        serde_json::from_slice(&bytes).map_err(|_| ApiError::bad_request())?;
    if remaining.is_some_and(|remaining| started.elapsed() >= remaining) {
        headquarters_remaining(&gateway, &caller, ROUTE).await?;
    }
    let relay = gateway.relay().ok_or_else(ApiError::unavailable)?;
    // The asker, at whichever gateway it is, takes the answer from its own address.
    relay
        .answer(&id, &MailBody::SourceReadAnswer { answer })
        .await
        .map_err(|error| {
            tracing::warn!("a tracker answer cannot be mailed: {error}");
            ApiError::unavailable()
        })?;
    Ok(StatusCode::NO_CONTENT)
}
