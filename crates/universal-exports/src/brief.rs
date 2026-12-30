//! `GET /v1/user/brief?since=UNIX`: what waits for the person and what changed since a time the
//! caller names.
//!
//! The data a morning brief is written from, and nothing more: no text composed for the person,
//! no time zone, no last-brief time and no timer. Whoever asks says `since`, and AI6 keeps
//! nothing of the ask. Every read is made with the caller's own credential, so a key's scopes
//! narrow it as they narrow the routes behind it, and an assistant outside AI6 is not told of
//! another's proposals (attention leaves them out of a tool's answer).
//!
//! It is bounded by `[timeline]`: `since` is moved up to `attention_history` ago, the items to
//! `attention_items`, and the Missions to `attention_items` too.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};

use crate::attention::{self, Coverage, Item};
use crate::tasks::{self, QueuedTask};
use crate::{ApiError, Gateway, bearer, resolve_user, unix_timestamp};

/// `GET /v1/user/brief` filters.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BriefQuery {
    /// Unix seconds. What changed from then; as far back as `[timeline] attention_history`
    /// allows when left out.
    since: Option<f64>,
}

/// What the brief answers.
#[derive(Debug, Serialize)]
pub(crate) struct Digest {
    /// When the gateway made the reads, as Unix seconds.
    checked_at: f64,
    /// Where the brief starts, as Unix seconds: `since`, moved up when it was past the bound.
    since: f64,
    /// Whether `since` was moved up to `[timeline] attention_history`.
    capped: bool,
    /// What waits for the person, and the conditions that began since and have passed. An
    /// item's own `since` says when its condition began.
    items: Vec<Item>,
    /// Items past `[timeline] attention_items`, left out.
    omitted: usize,
    /// Missions queued through Moneypenny or an assistant outside AI6 that changed since.
    queued: Vec<QueuedTask>,
    /// Missions past the bound, left out.
    queued_omitted: usize,
    /// How each source of `items` was read.
    coverage: Vec<Coverage>,
    /// Whether every source was read: only then is "nothing waits" a fact.
    complete: bool,
    /// Whether nothing is current or unverified and the reads were complete.
    clear: bool,
    /// The answer in a sentence, saying what was not read.
    headline: String,
}

/// `GET /v1/user/brief`.
pub(crate) async fn read(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<BriefQuery>,
) -> Result<Json<Digest>, ApiError> {
    resolve_user(&gateway, bearer(&headers)?).await?;
    if query
        .since
        .is_some_and(|since| !since.is_finite() || since < 0.0)
    {
        return Err(ApiError::bad_request());
    }
    let now = unix_timestamp()?;
    // As far back as the bound allows: a `since` before it, or none, starts there.
    let floor = gateway
        .config
        .unex()
        .timeline
        .attention_history
        .get()
        .map_or(0.0, |back| (now - back.as_secs_f64()).max(0.0));
    let since = query.since.unwrap_or(floor).clamp(floor, now);
    let capped = query.since.is_some_and(|asked| asked < since);

    let kept = attention::summary(&gateway, &headers)
        .await?
        .keep(Some(since));
    let queued = tasks::queued(&gateway, &headers, Some(since)).await?;
    let waiting = kept.items.iter().filter(|item| item.is_waiting()).count();
    let mut coverage = kept.coverage;
    coverage.push(Coverage::queued_reads(
        now,
        queued.read,
        queued.unread,
        queued.failed,
    ));
    let complete = kept.complete && queued.complete();
    let headline = format!(
        "Since {}: {waiting} item(s) wait for the person, {} passed or began since, and \
         {} Mission(s) queued through an assistant changed.{}",
        ai6::wire::times::moment(since),
        kept.items.len() - waiting,
        queued.tasks.len(),
        if complete {
            ""
        } else {
            " Some sources could not be read: do not call this clear."
        }
    );
    Ok(Json(Digest {
        checked_at: now,
        since,
        capped,
        items: kept.items,
        omitted: kept.omitted,
        queued: queued.tasks,
        queued_omitted: queued.omitted,
        coverage,
        complete,
        clear: kept.clear && complete,
        headline,
    }))
}
