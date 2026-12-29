//! An MCP server's tools, listed on request, and the overlays each Station holds.
//!
//! The gateway starts no server and holds no secret: a person's request waits in the Registry
//! until a Station takes it, at any gateway (`GET /v1/station/mcp-tools/next`), starts the `[mcp.<name>]` command as a
//! Run would with the loadout secrets leased for the listing alone, and answers
//! (`POST /v1/station/mcp-tools/{id}/result`, at any gateway). The answer holds the server's own words about its
//! tools, which are data written by whoever wrote the server, and no secret value.
//!
//! Both user routes need `config.read`: on `config:mcp` to list a server's tools, on
//! `config:overlay` to read the overlays the Stations hold.

use std::sync::Arc;
use std::time::Duration;

use crate::relay::{MailBody, Relay, RelayError, Waiting};
use crate::{ApiError, Gateway, bearer, resolve_user, resource_action_allowed};
use ai6::wire::quartermaster::{McpToolsAsk, OverlaysHeld, StationOverlays};
use ai6::wire::refusal::Refusal;
use ai6::{McpToolsAnswer, McpToolsRequest};
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

/// The post of the requests any Station may take, and the start of a Station's own post.
const ANY_POST: &str = "mcp-tools:";

/// The kind of mail a request is, and the kind its answer is.
const REQUEST_KIND: &str = "mcp_tools";
const ANSWER_KIND: &str = "mcp_tools_answer";

/// The post of the requests that name `station`.
fn post_of(station: &str) -> String {
    format!("{ANY_POST}{station}")
}

/// The requests this gateway has sent and waits for. A request waits in the Registry, in the post
/// of the Station it names (or the post any Station takes from), until that Station takes it at
/// any gateway; the answer comes back the same way.
#[derive(Default)]
pub(crate) struct McpTools {
    waiting: Waiting,
}

impl McpTools {
    /// Mails `request` and waits up to `wait` for its answer; `None` when too many requests wait
    /// (here, or in one post) or no Station answered in time.
    async fn ask(
        &self,
        relay: &Arc<Relay>,
        request: McpToolsRequest,
        most: ai6::Limit,
        wait: Duration,
    ) -> Option<McpToolsAnswer> {
        let _slot = self.waiting.admit(most)?;
        let id = request.id.clone();
        let post = request
            .station
            .as_deref()
            .map_or_else(|| ANY_POST.to_owned(), post_of);
        let body = MailBody::McpTools { request };
        match relay
            .ask_as(&id, &post, &body, most.or_max(), &[ANSWER_KIND], wait)
            .await
        {
            Ok(MailBody::McpToolsAnswer { answer }) => Some(answer),
            Ok(_) => None,
            Err(RelayError::Timeout | RelayError::Full) => None,
            Err(error) => {
                tracing::warn!("an MCP tools request cannot be mailed: {error}");
                None
            }
        }
    }
}

/// The resource the MCP server records are held on.
fn mcp_resource() -> String {
    format!(
        "config:{}",
        ai6::directorates::m::config::ConfigRecord::Mcp.name()
    )
}

/// The resource the overlay records are held on.
fn overlay_resource() -> String {
    format!(
        "config:{}",
        ai6::directorates::m::config::ConfigRecord::Overlay.name()
    )
}

/// The person `headers` names, once they hold `config.read` on `resource`.
pub(crate) async fn reader(
    gateway: &Gateway,
    headers: &HeaderMap,
    resource: String,
) -> Result<ai6::Person, ApiError> {
    let person = resolve_user(gateway, bearer(headers)?).await?;
    if resource_action_allowed(gateway, person.clone(), resource.clone(), "config.read").await? {
        Ok(person)
    } else {
        Err(ApiError::refused(
            StatusCode::FORBIDDEN,
            format!("this needs config.read on {resource}"),
        ))
    }
}

/// `POST /v1/user/mcp/{name}/tools`: starts `[mcp.<name>]` on a Station, lists its tools and
/// stops it. The body may be `{"station_id": ID}`; the answer is `{server, station_id, at,
/// server_info, tools: [{name, description, input_schema}], error}`, with `error` the server's
/// own reason when it could not be listed. `404` when no such server is configured, `504` when no
/// Station answered in time. Needs `config.read` on `config:mcp`; every request is audited.
pub(crate) async fn tools(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(name): Path<String>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let person = reader(&gateway, &headers, mcp_resource()).await?;
    let asked: McpToolsAsk = if body.iter().all(u8::is_ascii_whitespace) {
        McpToolsAsk::default()
    } else {
        serde_json::from_slice(&body).map_err(|_| ApiError::bad_request())?
    };
    if asked
        .station_id
        .as_deref()
        .is_some_and(|id| !ai6::ConfigScope::is_plain(id))
    {
        return Err(ApiError::bad_request());
    }
    let source = gateway.roster.clone().ok_or_else(ApiError::unavailable)?;
    let wanted = name.clone();
    let configured = tokio::task::spawn_blocking(move || {
        source.definitions(
            ai6::directorates::m::config::ConfigRecord::Mcp,
            &ai6::ConfigScope::Global,
        )
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::unavailable())?
    .records
    .iter()
    .any(|(key, _)| *key == wanted);
    if !configured {
        return Err(ApiError::not_found());
    }
    write_audit(&gateway, &person, &name, asked.station_id.as_deref()).await?;
    let limits = crate::moneypenny::gateway_limits(&gateway);
    let request = McpToolsRequest {
        id: uuid::Uuid::new_v4().to_string(),
        server: name,
        station: asked.station_id,
    };
    let relay = gateway.relay().ok_or_else(ApiError::unavailable)?;
    let answer = gateway
        .mcp_tools
        .ask(relay, request, limits.source_reads, limits.source_wait.0)
        .await;
    Ok(match answer {
        Some(answer) => Json(answer).into_response(),
        None => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(Refusal {
                error: Some(
                    "no Station answered the request for the server's tools in time".to_owned(),
                ),
            }),
        )
            .into_response(),
    })
}

async fn write_audit(
    gateway: &Gateway,
    person: &ai6::Person,
    server: &str,
    station: Option<&str>,
) -> Result<(), ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let target = match station {
        Some(station) => format!("mcp {server} (station:{station})"),
        None => format!("mcp {server}"),
    };
    let record = ai6::AuditRecord {
        id: format!("mcp-tools-{}", uuid::Uuid::new_v4().simple()),
        actor: crate::actor_of(person),
        action: "mcp.tools".to_owned(),
        operation: String::new(),
        resource: Some(mcp_resource()),
        target: ai6::bounds::one_line_cut(&target, gateway.config.unex().text.roster_target_bytes),
        at: crate::unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.record_audit(&record))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

/// `GET /v1/user/overlays`: `{"stations": [{station, overlays: [{name, digest, commit?, skills,
/// has_bin, has_python, at}]}]}`, what each Station reported of its overlay store at its last
/// check-in; a Station that reports none is not listed. No path and no secret is in it. Needs
/// `config.read` on `config:overlay`.
pub(crate) async fn overlays(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<OverlaysHeld>, ApiError> {
    reader(&gateway, &headers, overlay_resource()).await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let stations = tokio::task::spawn_blocking(move || {
        let mut stations = Vec::new();
        for station in registry
            .stations(Duration::MAX)
            .map_err(|_| ApiError::internal())?
        {
            let station_id = station.station().to_owned();
            let Some(overlays) = station.into_check_in().overlays else {
                continue;
            };
            stations.push(StationOverlays {
                station: station_id,
                overlays,
            });
        }
        stations.sort_by(|left, right| left.station.cmp(&right.station));
        Ok::<_, ApiError>(stations)
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(Json(OverlaysHeld { stations }))
}

#[derive(Deserialize)]
pub(crate) struct StationQuery {
    station: Option<String>,
    wait_ms: Option<u64>,
}

/// `GET /v1/station/mcp-tools/next?station=&wait_ms=`: the oldest request this Station may take,
/// `204` when none comes within `wait_ms`, held to `[assistant.gateway] max_wait`.
pub(crate) async fn next(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<StationQuery>,
) -> Result<Response, ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(|_| ApiError::unauthorized())?;
    let station = query.station.ok_or_else(ApiError::bad_request)?;
    let most = crate::moneypenny::gateway_limits(&gateway).max_wait.0;
    let wait = Duration::from_millis(query.wait_ms.unwrap_or_default()).min(most);
    if !ai6::ConfigScope::is_plain(&station) {
        return Err(ApiError::bad_request());
    }
    let relay = gateway.relay().ok_or_else(ApiError::unavailable)?;
    // The Station's own post first, then the one any Station may take from; only requests, so
    // what else comes to be left in either is for its own taker.
    let posts = [post_of(&station), ANY_POST.to_owned()];
    let posts: Vec<&str> = posts.iter().map(String::as_str).collect();
    let taken = relay
        .take_any(&posts, &[REQUEST_KIND], wait)
        .await
        .map_err(|error| {
            tracing::warn!("an MCP tools request cannot be taken: {error}");
            ApiError::unavailable()
        })?;
    Ok(match taken.map(|delivered| delivered.body) {
        Some(MailBody::McpTools { request }) => Json(request).into_response(),
        _ => StatusCode::NO_CONTENT.into_response(),
    })
}

/// `POST /v1/station/mcp-tools/{id}/result`: the Station's answer to request `id`, held to
/// `[assistant.gateway] source_answer_bytes`; `404` when nobody waits for it any more.
pub(crate) async fn result(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body,
) -> Result<StatusCode, ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(|_| ApiError::unauthorized())?;
    let most = crate::moneypenny::gateway_limits(&gateway).source_answer_bytes;
    let bytes = axum::body::to_bytes(body, most.or_max())
        .await
        .map_err(|_| ApiError::payload_too_large())?;
    let answer: McpToolsAnswer =
        serde_json::from_slice(&bytes).map_err(|_| ApiError::bad_request())?;
    let relay = gateway.relay().ok_or_else(ApiError::unavailable)?;
    relay
        .answer(&id, &MailBody::McpToolsAnswer { answer })
        .await
        .map_err(|error| {
            tracing::warn!("an MCP tools answer cannot be mailed: {error}");
            ApiError::unavailable()
        })?;
    Ok(StatusCode::NO_CONTENT)
}
