//! `GET /v1/user/tasks`: what an assistant queued for the person, and what waits on them.
//!
//! Both halves are read with the caller's own credential and derived on each request; nothing
//! is kept. A key's scopes narrow them as they narrow `/v1/missions` and `/v1/user/attention`.
//! What an outside assistant proposed and the person has not confirmed is attention's
//! `assistant_proposal` item, which a tool caller is never told of.

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::Serialize;

use ai6::wire::assistant_events::RouteView;

use crate::attention::{self, Coverage, Item};
use crate::moneypenny::routes::{Field, Page};
use crate::queued::{self, Via};
use crate::{ApiError, BoardMission, Gateway, MissionsQuery, bearer, resolve_user, unix_timestamp};

/// One Mission queued through Moneypenny or an assistant outside AI6.
#[derive(Debug, Serialize)]
pub(crate) struct QueuedTask {
    /// The Mission, as `GET /v1/missions` gives it.
    mission: BoardMission,
    /// Where it stands: its latest Run's state (a Run that reported none is `working`), or
    /// `queued` and the other states of a Mission with no Run.
    state: String,
    /// When it last changed, as Unix seconds: its latest Run's update, or when it was accepted.
    updated: f64,
    /// Through which door it was queued.
    via: Via,
    /// The Missions page on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<RouteView>,
    /// The same page as `app:/missions?...`, for a link in text.
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<String>,
}

/// The Missions queued through an assistant, newest change first, within a bound.
pub(crate) struct Queued {
    pub(crate) tasks: Vec<QueuedTask>,
    /// Missions left out: past `[timeline] attention_items`, or not looked at (`unread`).
    pub(crate) omitted: usize,
    /// Missions whose briefs were looked at.
    pub(crate) read: usize,
    /// Missions not looked at, past `[timeline] attention_reads`: the newest are read first.
    pub(crate) unread: usize,
    /// Briefs that could not be read.
    pub(crate) failed: usize,
}

impl Queued {
    /// Whether every Mission was looked at and every brief read.
    pub(crate) fn complete(&self) -> bool {
        self.unread == 0 && self.failed == 0
    }
}

/// Where a Mission stands and since when, from the board.
fn standing(mission: &BoardMission) -> (String, Option<f64>) {
    let latest = mission.runs.iter().max_by(|left, right| {
        left.updated_at
            .unwrap_or(0.0)
            .total_cmp(&right.updated_at.unwrap_or(0.0))
    });
    match (latest, &mission.pending) {
        (Some(run), _) => (
            run.state.clone().unwrap_or_else(|| "working".to_owned()),
            run.updated_at,
        ),
        (None, Some(pending)) => (pending.state.clone(), pending.at),
        (None, None) => ("queued".to_owned(), None),
    }
}

/// The caller's own Missions that were queued through Moneypenny or an assistant outside AI6,
/// as the caller may read them, and with `since` only those that changed at or after it.
///
/// What bounds the work: a Mission whose board time is before `since` is dropped before its brief
/// is read, and at most `[timeline] attention_reads` briefs are read, those of the Missions that
/// changed last first. The rest are counted in `unread`, so the answer says it is incomplete.
pub(crate) async fn queued(
    gateway: &Gateway,
    headers: &HeaderMap,
    since: Option<f64>,
) -> Result<Queued, ApiError> {
    let person = resolve_user(gateway, bearer(headers)?).await?;
    let (missions, _) = crate::listed_missions(gateway, headers, MissionsQuery::default()).await?;
    let timeline = &gateway.config.unex().timeline;
    // A Mission with no time on the board has not started: it is the newest.
    let mut candidates: Vec<(f64, BoardMission)> = missions
        .into_iter()
        .filter_map(|mission| {
            let at = standing(&mission).1;
            if since.is_some_and(|since| at.is_some_and(|at| at < since)) {
                return None;
            }
            Some((at.unwrap_or(f64::MAX), mission))
        })
        .collect();
    candidates.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.mission_id.cmp(&right.1.mission_id))
    });
    let reads = timeline.attention_reads;
    let mut unread = 0;
    if !reads.allows(candidates.len()) {
        unread = candidates.len() - reads.or_max();
        candidates.truncate(reads.or_max());
    }
    let missions: Vec<BoardMission> = candidates.into_iter().map(|(_, mission)| mission).collect();
    let looked_at = missions.len();
    let read = queued::entries(gateway, &person, &missions).await?;
    let mut found: Vec<(f64, Via, String, BoardMission)> = missions
        .into_iter()
        .filter_map(|mission| {
            let entry = read.found.get(&mission.mission_id)?;
            if !entry.mine {
                return None;
            }
            let via = entry.via?;
            let (state, at) = standing(&mission);
            let updated = [at, entry.received_at]
                .into_iter()
                .flatten()
                .fold(0.0, f64::max);
            since
                .is_none_or(|since| updated >= since)
                .then_some((updated, via, state, mission))
        })
        .collect();
    found.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.3.mission_id.cmp(&right.3.mission_id))
    });
    let limit = timeline.attention_items;
    let mut omitted = unread;
    if !limit.allows(found.len()) {
        omitted += found.len() - limit.or_max();
        found.truncate(limit.or_max());
    }
    let (marks, missions): (Vec<_>, Vec<_>) = found
        .into_iter()
        .map(|(updated, via, state, mission)| ((updated, via, state), mission))
        .unzip();
    let missions = gateway.enrich_missions(missions).await;
    let tasks = marks
        .into_iter()
        .zip(missions)
        .map(|((updated, via, state), mission)| {
            let (route, link) = attention::page_at(
                Page::Missions,
                vec![
                    ("operation_id", Field::Text(mission.operation_id.clone())),
                    ("mission_id", Field::Text(mission.mission_id.clone())),
                ],
            );
            QueuedTask {
                mission,
                state,
                updated,
                via,
                route,
                link,
            }
        })
        .collect();
    Ok(Queued {
        tasks,
        omitted,
        read: looked_at,
        unread,
        failed: read.failed,
    })
}

/// What `GET /v1/user/tasks` answers.
#[derive(Debug, Serialize)]
pub(crate) struct Tasks {
    /// When the gateway made the reads, as Unix seconds.
    checked_at: f64,
    /// Missions queued through Moneypenny or an assistant, newest change first.
    queued: Vec<QueuedTask>,
    /// Missions left out: past the bound, or not looked at.
    queued_omitted: usize,
    /// What waits for the person: attention's current and unverified items.
    waiting: Vec<Item>,
    /// Items past the bound, left out.
    waiting_omitted: usize,
    /// How each source was read, the queued Missions included.
    coverage: Vec<Coverage>,
    /// Whether every source was read and every queued Mission looked at: only then is an empty
    /// `waiting` or `queued` a fact.
    complete: bool,
}

/// `GET /v1/user/tasks`.
pub(crate) async fn read(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<Tasks>, ApiError> {
    resolve_user(&gateway, bearer(&headers)?).await?;
    let checked_at = unix_timestamp()?;
    let queued = queued(&gateway, &headers, None).await?;
    let waiting = attention::summary(&gateway, &headers).await?.keep(None);
    let mut coverage = waiting.coverage;
    coverage.push(Coverage::queued_reads(
        checked_at,
        queued.read,
        queued.unread,
        queued.failed,
    ));
    let complete = waiting.complete && queued.complete();
    Ok(Json(Tasks {
        checked_at,
        queued: queued.tasks,
        queued_omitted: queued.omitted,
        waiting: waiting.items,
        waiting_omitted: waiting.omitted,
        coverage,
        complete,
    }))
}
