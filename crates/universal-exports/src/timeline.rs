//! The Operation activity timeline: one authorized, redacted, cursor-paginated view of what
//! changed across an Operation.
//!
//! Items come from two durable sources in the shared Registry: the activity events
//! (`ai6::TimelineEvent`: lifecycle transitions, control outcomes, Cables sent, Sleeper
//! authorizations) and the audit records (Mission requests and controls, proposal
//! decisions, Agent role, quarantine and Station settings changes). Live terminal frames
//! are never part of it.

use ai6::TimelineDetailKey;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use ai6::directorates::registry::backend::RegistryBackend;
use ai6::{
    AuditRecord, AuthorizationRequest, Authorizer, EventQuery, TimelineDetail, TimelineEvent,
};
use ai6_diptel::{MissionId, OperationId};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};

use crate::controls::ControlStatus;
use crate::{ApiError, Gateway, authorize_operation_action, bearer, resolve_user, unix_timestamp};

/// Audit actions whose target is a Mission ID.
const MISSION_AUDITS: [&str; 7] = [
    "mission.create.requested",
    "mission.cancel",
    "mission.retry",
    "mission.retake",
    "mission.resume",
    "mission.rename",
    "run.interrupt",
];

/// One entry of an Operation's activity timeline: metadata only.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineItem {
    /// Stable identity: `event:<id>` for an activity event, `audit:<id>` for an audit record.
    pub id: String,
    /// When it happened, as Unix seconds.
    pub at: f64,
    /// `lifecycle`, `control`, `cable`, `sleeper` or `audit`.
    pub kind: String,
    /// What happened: a Mission state, `<action>.<outcome>`, `sent`, `authorized`,
    /// `revoked`, or the audit action.
    pub action: String,
    /// The Operation whose timeline this is.
    pub operation_id: String,
    /// The Station involved, when known.
    pub station_id: Option<String>,
    /// The Mission involved, when there is one: its UID.
    pub mission_id: Option<String>,
    /// What that Mission is called now.
    pub handle: Option<String>,
    /// The Run involved, when there is one.
    pub run_id: Option<String>,
    /// Who acted: a person ID or an Agent codename.
    pub actor: Option<String>,
    /// An audit record's target: a Mission, proposal, role, Agent or setting name.
    pub target: Option<String>,
    /// Further safe identifiers and names.
    pub detail: TimelineDetail,
}

/// One page of a timeline, newest first.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelinePage {
    /// The Operation.
    pub operation_id: String,
    /// At most the requested number of items, newest first.
    pub items: Vec<TimelineItem>,
    /// Pass back as `cursor` for the next, older page; absent on the last page.
    pub next_cursor: Option<String>,
    /// The sources that could not be read in full, empty when every one was. An answer with
    /// items and a gap is a page of what could be read, not a page of everything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<TimelineGap>,
}

/// A source of the timeline that was not read in full.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineGap {
    /// `events`, `audit:operation:<id>` or `audit:station:<id>`.
    pub source: String,
    /// Why it was not read in full.
    pub status: TimelineGapStatus,
}

/// Why a source of the timeline was not read in full.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineGapStatus {
    /// The read failed.
    Unavailable,
    /// The store holds more records than `[registry.limits.audit] records`, and its oldest
    /// were not read.
    Cut,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TimelineQuery {
    cursor: Option<String>,
    mission: Option<String>,
    limit: Option<usize>,
    /// Read forward: only items newer than this cursor (a `next_cursor` or an item's position),
    /// oldest first.
    after: Option<String>,
    /// Read forward from a time, in Unix seconds, inclusive: as `after`, from the first item at
    /// or after it.
    since: Option<f64>,
    /// Only items at this Station.
    station: Option<String>,
    /// Only items of this Run.
    run: Option<String>,
    /// Only the events of this Sleeper.
    sleeper: Option<String>,
    /// Only the events of this charge (`m`, `operation:<codename>` or `station:<id>`).
    charge: Option<String>,
}

/// What a timeline read is limited to: every field set must hold.
#[derive(Default)]
struct Scope {
    mission: Option<String>,
    station: Option<String>,
    run: Option<String>,
    sleeper: Option<String>,
    charge: Option<String>,
}

impl Scope {
    fn matches(&self, item: &TimelineItem) -> bool {
        let same = |want: &Option<String>, have: Option<&String>| {
            want.as_ref().is_none_or(|want| have == Some(want))
        };
        same(&self.mission, item.mission_id.as_ref())
            && same(&self.station, item.station_id.as_ref())
            && same(&self.run, item.run_id.as_ref())
            && self.sleeper.as_ref().is_none_or(|name| {
                item.kind == "sleeper" && item.detail.get(TimelineDetailKey::Sleeper) == Some(name)
            })
            && self.charge.as_ref().is_none_or(|scope| {
                item.kind == "charge"
                    && item.actor.as_deref() == Some(format!("charge:{scope}").as_str())
            })
    }
}

impl Scope {
    /// What this asks of the events of `operation`: at most `need` of them, the oldest from
    /// `start` on, or the newest before `cursor`. An event it answers may still not match.
    fn events(
        &self,
        operation: &str,
        chars: usize,
        need: usize,
        start: Option<&Position>,
        cursor: Option<&Position>,
    ) -> EventQuery {
        let mut asked = EventQuery::new(operation);
        // An item shows no more than `chars` of a name, so a longer one is compared as it shows.
        let whole = |name: &&String| name.chars().count() < chars;
        let mut every = true;
        for (name, add) in [
            (&self.mission, EventQuery::mission as fn(_, String) -> _),
            (&self.station, EventQuery::station),
            (&self.run, EventQuery::run),
        ] {
            match name.as_ref() {
                Some(name) if whole(&name) => asked = add(asked, name.clone()),
                name => every &= name.is_none(),
            }
        }
        if self.sleeper.is_some() {
            asked = asked.kind("sleeper");
            // Which Sleeper is in the detail, which no query names.
            every = false;
        }
        if let Some(scope) = &self.charge {
            asked = asked.kind("charge");
            match format!("charge:{scope}") {
                actor if whole(&&actor) => asked = asked.actor(actor),
                _ => every = false,
            }
        }
        if let Some((at, id)) = cursor {
            asked = asked.before(*at, event_place(id));
        }
        if let Some((at, id)) = start {
            asked = asked.after(*at, event_place(id));
        }
        match (every, start) {
            (false, _) => asked,
            (true, Some(_)) => asked.oldest(need),
            (true, None) => asked.newest(need),
        }
    }
}

/// The ID that stands among the events of one time where the item `id` stands among the items of
/// that time: `event:<id>` after every audit item.
fn event_place(id: &str) -> String {
    match id.strip_prefix("event:") {
        Some(event) => event.to_owned(),
        None if id > "event:" => char::MAX.to_string(),
        None => String::new(),
    }
}

/// Text from a record as the timeline shows it: no control characters, bounded.
fn clean(value: &str, chars: usize) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(chars)
        .collect()
}

fn clean_option(value: Option<&str>, chars: usize) -> Option<String> {
    value
        .map(|value| clean(value, chars))
        .filter(|value| !value.is_empty())
}

fn from_event(event: TimelineEvent, chars: usize) -> TimelineItem {
    TimelineItem {
        id: format!("event:{}", event.id),
        at: event.at,
        kind: clean(&event.kind, chars),
        action: clean(&event.action, chars),
        operation_id: clean(&event.operation, chars),
        station_id: clean_option(event.station.as_deref(), chars),
        mission_id: clean_option(event.mission.as_deref(), chars),
        handle: None,
        run_id: clean_option(event.run.as_deref(), chars),
        actor: clean_option(event.actor.as_deref(), chars),
        target: None,
        detail: event
            .detail
            .iter()
            .map(|(key, value)| {
                (
                    TimelineDetailKey::from_name(clean(key.as_str(), chars)),
                    clean(value, chars),
                )
            })
            .collect(),
    }
}

fn from_audit(record: &AuditRecord, operation: &str, chars: usize) -> TimelineItem {
    TimelineItem {
        id: format!("audit:{}", record.id),
        at: record.at,
        kind: "audit".to_owned(),
        action: clean(&record.action, chars),
        operation_id: operation.to_owned(),
        station_id: clean_option(
            record
                .resource
                .as_deref()
                .and_then(|resource| resource.strip_prefix("station:")),
            chars,
        ),
        mission_id: MISSION_AUDITS
            .contains(&record.action.as_str())
            .then(|| clean(&record.target, chars)),
        handle: None,
        run_id: None,
        actor: clean_option(Some(&record.actor), chars),
        target: clean_option(Some(&record.target), chars),
        detail: TimelineDetail::default(),
    }
}

/// An opaque position: the item's time bits and identity.
fn cursor_of(item: &TimelineItem) -> String {
    format!("{:016x}.{}", item.at.to_bits(), item.id)
}

fn parse_cursor(cursor: &str) -> Option<(f64, String)> {
    let (bits, id) = cursor.split_once('.')?;
    if bits.len() != 16 || id.is_empty() || id.len() > 300 {
        return None;
    }
    let at = f64::from_bits(u64::from_str_radix(bits, 16).ok()?);
    at.is_finite().then(|| (at, id.to_owned()))
}

/// Newest first; ties broken by identity so the order never changes between pages.
fn newer_first(left: &TimelineItem, right: &TimelineItem) -> std::cmp::Ordering {
    right
        .at
        .total_cmp(&left.at)
        .then_with(|| right.id.cmp(&left.id))
}

/// A position in the timeline: the item's time and identity.
type Position = (f64, String);

fn position_order(left: &Position, right: &Position) -> std::cmp::Ordering {
    left.0
        .total_cmp(&right.0)
        .then_with(|| left.1.cmp(&right.1))
}

/// One audit source: what is asked of the Registry, and whether it holds the Operation's own
/// records (else a Station's, which name no Operation).
struct Source {
    name: String,
    asked: ai6::AuditQuery,
    own: bool,
}

/// What one audit source gave.
struct SourceRead {
    items: Vec<TimelineItem>,
    /// Where the scan stopped before the source ran out, when it did.
    frontier: Option<Position>,
    /// The store held more records than it reads, so the oldest were not.
    cut: bool,
}

/// Notes that `source` could not be read, in the answer and in the log.
fn gap(source: &str, error: &std::io::Error) -> TimelineGap {
    tracing::warn!(%source, %error, "a timeline source could not be read");
    TimelineGap {
        source: source.to_owned(),
        status: TimelineGapStatus::Unavailable,
    }
}

/// The audit cursor that admits what the timeline cursor at `(at, id)` admits: the records
/// whose item (`audit:<id>`) sorts before it.
fn audit_cursor(at: f64, id: &str) -> ai6::AuditCursor {
    let id = match id.strip_prefix("audit:") {
        Some(record) => record.to_owned(),
        // Every audit item sorts before an identity past `audit:`, and after one before it.
        None if id > "audit:" => char::MAX.to_string(),
        None => String::new(),
    };
    ai6::AuditCursor { at, id }
}

/// Reads one source newest first, a page at a time, until `need` records `keep` accepts are
/// found, the source runs out or `scan` records were looked at.
fn read_source(
    registry: &dyn RegistryBackend,
    mut asked: ai6::AuditQuery,
    scan: ai6::Limit,
    need: usize,
    floor: Option<f64>,
    mut keep: impl FnMut(&AuditRecord) -> Option<TimelineItem>,
) -> std::io::Result<SourceRead> {
    let mut read = SourceRead {
        items: Vec::new(),
        frontier: None,
        cut: false,
    };
    let mut scanned = 0_u64;
    loop {
        let page = registry.audit_page(&asked)?;
        read.cut |= page.cut;
        for record in page.records {
            // Newest first: nothing older than the floor is wanted, so the scan is done.
            if floor.is_some_and(|floor| record.at < floor) {
                return Ok(read);
            }
            scanned += 1;
            if let Some(item) = keep(&record) {
                read.items.push(item);
                if read.items.len() >= need && floor.is_none() {
                    return Ok(read);
                }
            }
            if scan.get().is_some_and(|most| scanned >= most) {
                read.frontier = Some((record.at, format!("audit:{}", record.id)));
                return Ok(read);
            }
        }
        match page.next {
            Some(cursor) => asked.before = Some(cursor),
            None => return Ok(read),
        }
    }
}

/// `items` with what each one's Mission is called now.
fn with_handles(registry: &dyn RegistryBackend, mut items: Vec<TimelineItem>) -> Vec<TimelineItem> {
    let mut handles = BTreeMap::new();
    for item in &mut items {
        if let Some(mission) = &item.mission_id {
            item.handle = handles
                .entry(mission.clone())
                .or_insert_with(|| {
                    registry
                        .resolve_mission(mission)
                        .ok()
                        .flatten()
                        .map(|found| found.handle)
                })
                .clone();
        }
    }
    items
}

pub(crate) async fn operation_timeline(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
    Query(query): Query<TimelineQuery>,
) -> Result<Json<TimelinePage>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    let table = &gateway.config.unex().timeline;
    let limit = query
        .limit
        .unwrap_or_else(|| usize::try_from(table.page).unwrap_or(usize::MAX));
    if limit == 0 || !table.max_page.allows(limit) {
        return Err(ApiError::bad_request());
    }
    let mission = query
        .mission
        .map(MissionId::new)
        .transpose()
        .map_err(|_| ApiError::bad_request())?;
    let mission = match mission {
        Some(mission) => Some(crate::mission_key(&gateway, mission.as_str()).await?),
        None => None,
    };
    let cursor = query
        .cursor
        .as_deref()
        .map(|cursor| parse_cursor(cursor).ok_or_else(ApiError::bad_request))
        .transpose()?;
    // Reading forward starts after a cursor, or at a time; the later of them when both are given.
    let after = query
        .after
        .as_deref()
        .map(|cursor| parse_cursor(cursor).ok_or_else(ApiError::bad_request))
        .transpose()?;
    let since = match query.since {
        Some(at) if at.is_finite() => Some((at, String::new())),
        Some(_) => return Err(ApiError::bad_request()),
        None => None,
    };
    let from = match (after, since) {
        (Some(after), Some(since)) => Some(if position_order(&after, &since).is_gt() {
            after
        } else {
            since
        }),
        (after, since) => after.or(since),
    };
    if from.is_some() && cursor.is_some() {
        return Err(ApiError::bad_request());
    }
    let scope = Scope {
        mission,
        station: query.station,
        run: query.run,
        sleeper: query.sleeper,
        charge: query.charge,
    };
    authorize_operation_action(&gateway, person.clone(), &operation, "audit.read").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let authorizer = gateway.authorizer()?;
    let operation = operation.to_string();
    let chars = table.text_chars.or_max();
    let page_size = table
        .max_audit_page
        .get()
        .and_then(|most| usize::try_from(most).ok())
        .unwrap_or(500);
    let scan = table.audit_scan;
    let page = tokio::task::spawn_blocking(move || {
        let mut gaps = Vec::new();
        let mut items = Vec::new();
        let hosts = registry
            .stations(Duration::MAX)
            .map_err(|_| ApiError::internal())?
            .into_iter()
            .filter(|station| station.check_in().common.operations.contains(&operation))
            .map(|station| station.station().to_owned())
            .collect::<BTreeSet<_>>();
        // The Operation's own records, then each Station's the person may read: every source is
        // asked of the Registry for its own newest records, so one is found however many
        // newer ones other Operations wrote, and each source keeps its own position.
        let mut sources = vec![Source {
            name: format!("audit:operation:{operation}"),
            asked: ai6::AuditQuery::new(page_size).operation(operation.clone()),
            own: true,
        }];
        for station in &hosts {
            let allowed = authorizer
                .authorize(AuthorizationRequest {
                    person: person.clone(),
                    action: "audit.read".to_owned(),
                    resource: format!("station:{station}"),
                    ancestors: Vec::new(),
                })
                .map_err(|_| ApiError::internal())?
                .allowed;
            if allowed {
                sources.push(Source {
                    name: format!("audit:station:{station}"),
                    asked: ai6::AuditQuery::new(page_size).station(station.clone()),
                    own: false,
                });
            }
        }
        let mut frontier: Option<(f64, String)> = None;
        for mut source in sources {
            if let Some((at, id)) = &cursor {
                source.asked.before = Some(audit_cursor(*at, id));
            }
            let own = source.own;
            let floor = from.as_ref().map(|(at, _)| *at);
            let read = read_source(&*registry, source.asked, scan, limit + 1, floor, |record| {
                // A Station's own records are the ones that name no Operation.
                let mine = if own {
                    record.operation == operation
                } else {
                    record.operation.is_empty()
                };
                let item = mine.then(|| from_audit(record, &operation, chars))?;
                scope.matches(&item).then_some(item)
            });
            match read {
                Ok(read) => {
                    if read.cut {
                        gaps.push(TimelineGap {
                            source: source.name,
                            status: TimelineGapStatus::Cut,
                        });
                    }
                    items.extend(read.items);
                    if let Some(stopped) = read.frontier
                        && frontier
                            .as_ref()
                            .is_none_or(|held| position_order(&stopped, held).is_gt())
                    {
                        frontier = Some(stopped);
                    }
                }
                Err(error) => gaps.push(gap(&source.name, &error)),
            }
        }
        // After the audit sources: forward, the oldest events wanted are past where a scan stopped.
        let start = match (&from, &frontier) {
            (Some(from), Some(stopped)) if position_order(stopped, from).is_gt() => Some(stopped),
            (from, _) => from.as_ref(),
        };
        let asked = scope.events(&operation, chars, limit + 1, start, cursor.as_ref());
        match registry.find_events(&asked) {
            Ok(events) => {
                items.extend(events.into_iter().map(|event| from_event(event, chars)));
            }
            Err(error) => gaps.insert(0, gap("events", &error)),
        }
        items.retain(|item| scope.matches(item));
        items.sort_by(newer_first);
        if let Some(from) = &from {
            items.retain(|item| position_order(&(item.at, item.id.clone()), from).is_gt());
        }
        if let Some((at, id)) = &cursor {
            items.retain(|item| {
                item.at
                    .total_cmp(at)
                    .then_with(|| item.id.as_str().cmp(id.as_str()))
                    .is_lt()
            });
        }
        // A source that stopped scanning vouches for nothing older than where it stopped.
        if let Some(stopped) = &frontier {
            items.retain(|item| position_order(&(item.at, item.id.clone()), stopped).is_ge());
        }
        if let Some(from) = &from {
            // Forward: the oldest `limit` items after the position, oldest first, so a reader
            // that passes `next_cursor` as `after` goes on from the newest it was given and
            // misses none. A scan that stopped short leaves a hole after the position, said.
            if frontier.is_some() {
                gaps.push(TimelineGap {
                    source: "scan".to_owned(),
                    status: TimelineGapStatus::Cut,
                });
            }
            items.reverse();
            items.truncate(limit);
            let next_cursor = items.last().map(cursor_of).or_else(|| {
                (!from.1.is_empty()).then(|| format!("{:016x}.{}", from.0.to_bits(), from.1))
            });
            return Ok::<_, ApiError>(TimelinePage {
                operation_id: operation,
                items: with_handles(&*registry, items),
                next_cursor,
                gaps,
            });
        }
        let next_cursor = if items.len() > limit {
            Some(cursor_of(&items[limit - 1]))
        } else {
            frontier.map(|(at, id)| format!("{:016x}.{id}", at.to_bits()))
        };
        items.truncate(limit);
        Ok::<_, ApiError>(TimelinePage {
            operation_id: operation,
            items: with_handles(&*registry, items),
            next_cursor,
            gaps,
        })
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(Json(page))
}

/// Records a control's outcome in its Operation's timeline; the control stands either way.
pub(crate) async fn record_control(gateway: &Gateway, status: &ControlStatus) {
    let Some(registry) = gateway.registry.clone() else {
        return;
    };
    let Ok(at) = unix_timestamp() else {
        return;
    };
    let mut event = TimelineEvent::new(
        "control",
        format!("{}.{}", status.action, status.status),
        status.operation_id.clone(),
        status.finished_at.unwrap_or(at),
    )
    .station(status.station_id.clone())
    .mission(status.mission_id.clone())
    .actor(status.requested_by.clone())
    .detail(TimelineDetailKey::Control, status.control_id.clone());
    if let Some(run) = &status.run_id {
        event = event.run(run.clone());
    }
    if let Some(agent) = &status.agent {
        event = event.detail(TimelineDetailKey::Agent, agent.clone());
    }
    if let Some(state) = &status.state {
        event = event.detail(TimelineDetailKey::State, state.clone());
    }
    if let Some(reason) = &status.reason {
        event = event.detail(
            TimelineDetailKey::Reason,
            clean(reason, gateway.config.unex().timeline.text_chars.or_max()),
        );
    }
    let _ = tokio::task::spawn_blocking(move || registry.record_event(&event)).await;
}

/// A Run's lifecycle transition as the gateway saw it.
pub(crate) struct Transition {
    pub(crate) operation: String,
    pub(crate) mission: String,
    pub(crate) run: String,
    pub(crate) state: String,
    pub(crate) station: Option<String>,
    pub(crate) at: f64,
}

/// Records a lifecycle transition; publication stands either way.
pub(crate) async fn record_transition(gateway: &Gateway, transition: Transition) {
    let Some(registry) = gateway.registry.clone() else {
        return;
    };
    let mut event = TimelineEvent::new(
        "lifecycle",
        transition.state,
        transition.operation,
        transition.at,
    )
    .mission(transition.mission)
    .run(transition.run);
    if let Some(station) = transition.station {
        event = event.station(station);
    }
    let _ = tokio::task::spawn_blocking(move || registry.record_event(&event)).await;
}

#[cfg(test)]
mod tests {
    use ai6::directorates::registry::backend::*;
    use ai6::{AuditRecord, TimelineEvent};
    use axum::http::StatusCode;

    use crate::controls::tests::{STATION_TOKEN, Served, ask, report, restarted, served, take};

    async fn timeline(served: &Served, token: &str, query: &str) -> reqwest::Response {
        reqwest::Client::new()
            .get(format!(
                "{}/v1/user/operations/G/timeline{query}",
                served.base
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    }

    async fn page(served: &Served, token: &str, query: &str) -> serde_json::Value {
        let response = timeline(served, token, query).await;
        assert_eq!(response.status(), StatusCode::OK);
        response.json().await.unwrap()
    }

    async fn publish(served: &Served, path: &str, body: Vec<u8>, json: bool) {
        let mut request = reqwest::Client::new()
            .post(format!("{}/v1/station/runs/run-g/{path}", served.base))
            .bearer_auth(STATION_TOKEN)
            .body(body);
        if json {
            request = request.header("content-type", "application/json");
        }
        assert_eq!(request.send().await.unwrap().status(), StatusCode::ACCEPTED);
    }

    fn lifecycle(state: &str) -> Vec<u8> {
        serde_json::json!({"operation_id": "G", "mission_id": "mission-g", "state": state})
            .to_string()
            .into_bytes()
    }

    fn ids(page: &serde_json::Value) -> Vec<String> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn the_timeline_correlates_lifecycle_controls_and_audit_without_content() {
        let served = served().await;
        publish(&served, "lifecycle/1", lifecycle("working"), true).await;
        publish(&served, "lifecycle/2", lifecycle("working"), true).await;
        publish(&served, "terminal/3", b"TERMINAL-SECRET".to_vec(), false).await;
        publish(&served, "lifecycle/4", lifecycle("blocked"), true).await;
        let asked = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({
                "action": "resume",
                "message": "carry on, MESSAGE-SECRET",
                "idempotency_key": "resume-1"
            }),
        )
        .await;
        assert_eq!(asked.status(), StatusCode::ACCEPTED);
        let control = take(&served, "worker").await.unwrap();
        assert_eq!(
            report(
                &served,
                control.control_id().as_str(),
                serde_json::json!({
                    "station": "worker", "outcome": "applied", "state": "working", "reason": null
                }),
            )
            .await,
            StatusCode::NO_CONTENT
        );
        served
            .registry
            .record_event(&TimelineEvent::new("sleeper", "authorized", "L", 5.0))
            .unwrap();
        served
            .registry
            .record_audit(&AuditRecord {
                id: "settings-1".to_owned(),
                actor: "operator-007".to_owned(),
                action: "station.settings.update".to_owned(),
                operation: String::new(),
                resource: Some("station:worker".to_owned()),
                target: "max_concurrent_missions".to_owned(),
                at: 6.0,
            })
            .unwrap();

        let viewed = page(&served, &served.viewer, "").await;
        let text = viewed.to_string();
        assert!(!text.contains("SECRET"), "{text}");
        let items = viewed["items"].as_array().unwrap();
        let actions = items
            .iter()
            .map(|item| {
                (
                    item["kind"].as_str().unwrap(),
                    item["action"].as_str().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        // Newest first; a repeated state is not a second transition; another Operation's
        // events and Station records the viewer may not read stay out.
        assert_eq!(
            actions,
            [
                ("control", "resume.applied"),
                ("audit", "mission.resume"),
                ("lifecycle", "blocked"),
                ("lifecycle", "working"),
            ]
        );
        assert!(
            items
                .iter()
                .all(|item| item["mission_id"] == "mission-g" && item["operation_id"] == "G")
        );
        assert_eq!(items[0]["station_id"], "worker");
        assert_eq!(items[0]["actor"], "operator-007");
        assert_eq!(items[0]["detail"]["state"], "working");
        assert_eq!(items[2]["run_id"], "run-g");
        assert_eq!(viewed["next_cursor"], serde_json::Value::Null);

        // The operator may read the Station's records too.
        let operated = page(&served, &served.operator, "").await;
        assert!(operated["items"].as_array().unwrap().iter().any(|item| {
            item["action"] == "station.settings.update" && item["station_id"] == "worker"
        }));

        let filtered = page(&served, &served.viewer, "?mission=mission-g").await;
        assert_eq!(ids(&filtered), ids(&viewed));
        let other = page(&served, &served.viewer, "?mission=mission-x").await;
        assert!(ids(&other).is_empty());
    }

    #[tokio::test]
    async fn pages_follow_the_cursor_without_gaps_or_repeats() {
        let served = served().await;
        for (index, at) in [10.0, 20.0, 20.0, 30.0, 40.0, 50.0, 60.0]
            .into_iter()
            .enumerate()
        {
            let mut event = TimelineEvent::new("lifecycle", "working", "G", at)
                .mission("mission-g")
                .run("run-g");
            event.id = format!("event-{index}");
            served.registry.record_event(&event).unwrap();
        }
        let everything = ids(&page(&served, &served.viewer, "?limit=200").await);
        assert_eq!(everything.len(), 7);

        let mut seen = Vec::new();
        let mut query = "?limit=3".to_owned();
        loop {
            let current = page(&served, &served.viewer, &query).await;
            seen.extend(ids(&current));
            if seen.len() == 3 {
                // A newer event arriving between pages does not shift the older ones.
                served
                    .registry
                    .record_event(&TimelineEvent::new("lifecycle", "done", "G", 99.0))
                    .unwrap();
            }
            match current["next_cursor"].as_str() {
                Some(cursor) => query = format!("?limit=3&cursor={cursor}"),
                None => break,
            }
        }
        assert_eq!(seen, everything);

        for invalid in ["?limit=0", "?limit=201", "?cursor=nonsense", "?unknown=1"] {
            assert_eq!(
                timeline(&served, &served.viewer, invalid).await.status(),
                StatusCode::BAD_REQUEST,
                "{invalid}"
            );
        }
    }

    #[tokio::test]
    async fn a_cursor_reads_on_through_a_gateway_that_restarted() {
        let served = served().await;
        for (id, at) in [("one", 10.0), ("two", 20.0)] {
            let mut event = TimelineEvent::new("lifecycle", "working", "G", at);
            event.id = id.to_owned();
            served.registry.record_event(&event).unwrap();
        }
        let first = page(&served, &served.viewer, "?since=0&limit=1").await;
        assert_eq!(ids(&first), ["event:one"]);
        let cursor = first["next_cursor"].as_str().unwrap();
        let again = restarted(&served).await;
        let answer = reqwest::Client::new()
            .get(format!(
                "{}/v1/user/operations/G/timeline?after={cursor}",
                again.base
            ))
            .bearer_auth(&served.viewer)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        assert_eq!(
            ids(&answer.json().await.unwrap()),
            ["event:two"],
            "neither again nor skipped"
        );
    }

    #[tokio::test]
    async fn a_forward_read_goes_on_from_its_cursor_and_a_scope_narrows_it() {
        let served = served().await;
        let record = |index: usize, at: f64, station: Option<&str>| {
            let mut event = TimelineEvent::new("lifecycle", "working", "G", at)
                .mission("mission-g")
                .run("run-g");
            if let Some(station) = station {
                event = event.station(station);
            }
            event.id = format!("event-{index}");
            served.registry.record_event(&event).unwrap();
        };
        record(0, 10.0, None);
        record(1, 20.0, Some("worker"));
        record(2, 30.0, None);

        // Forward from a time: the oldest first, and the cursor names the newest given.
        let first = page(&served, &served.viewer, "?since=0&limit=2").await;
        assert_eq!(ids(&first), ["event:event-0", "event:event-1"]);
        let cursor = first["next_cursor"].as_str().unwrap().to_owned();

        // Newer items arrive; going on from the cursor gives them, each once.
        record(3, 40.0, None);
        let second = page(&served, &served.viewer, &format!("?after={cursor}")).await;
        assert_eq!(ids(&second), ["event:event-2", "event:event-3"]);
        let cursor = second["next_cursor"].as_str().unwrap().to_owned();
        let quiet = page(&served, &served.viewer, &format!("?after={cursor}")).await;
        assert!(ids(&quiet).is_empty(), "{quiet}");
        assert_eq!(quiet["next_cursor"].as_str(), Some(cursor.as_str()));

        // A scope narrows what is read, forward or back.
        let at_station = page(&served, &served.viewer, "?since=0&station=worker").await;
        assert_eq!(ids(&at_station), ["event:event-1"]);
        let of_run = page(&served, &served.viewer, "?run=run-g").await;
        assert_eq!(of_run["items"].as_array().unwrap().len(), 4);
        let of_other = page(&served, &served.viewer, "?run=run-x").await;
        assert!(ids(&of_other).is_empty());

        // A cursor reads back and `after` forward: not both.
        for invalid in [
            format!("?after={cursor}&cursor={cursor}"),
            "?since=nan".to_owned(),
            "?after=nonsense".to_owned(),
        ] {
            assert_eq!(
                timeline(&served, &served.viewer, &invalid).await.status(),
                StatusCode::BAD_REQUEST,
                "{invalid}"
            );
        }
    }

    #[tokio::test]
    async fn another_operations_timeline_is_refused() {
        let served = served().await;
        let refused = reqwest::Client::new()
            .get(format!("{}/v1/user/operations/L/timeline", served.base))
            .bearer_auth(&served.viewer)
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let anonymous = reqwest::Client::new()
            .get(format!("{}/v1/user/operations/G/timeline", served.base))
            .send()
            .await
            .unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn version_one_timeline_detail_keeps_its_wire_bytes() {
        let stored = r#"{"id":"fixed","at":1.0,"kind":"control","action":"cancel.applied","operation":"G","mission":"m-1","detail":{"agent":"ada","control":"c-1","state":"abandoned"}}"#;
        let event: TimelineEvent = serde_json::from_str(stored).unwrap();
        assert_eq!(serde_json::to_string(&event).unwrap(), stored);

        let served = served().await;
        served.registry.record_event(&event).unwrap();
        let response = timeline(&served, &served.viewer, "?mission=m-1").await;
        assert_eq!(response.status(), StatusCode::OK);
        let fixture = r#"{"operation_id":"G","items":[{"id":"event:fixed","at":1.0,"kind":"control","action":"cancel.applied","operation_id":"G","station_id":null,"mission_id":"m-1","handle":null,"run_id":null,"actor":null,"target":null,"detail":{"agent":"ada","control":"c-1","state":"abandoned"}}],"next_cursor":null}"#;
        assert_eq!(response.text().await.unwrap(), fixture);
        let page: super::TimelinePage = serde_json::from_str(fixture).unwrap();
        assert_eq!(serde_json::to_string(&page).unwrap(), fixture);
    }

    fn audit(id: &str, operation: &str, resource: &str, at: f64) -> AuditRecord {
        AuditRecord {
            id: id.to_owned(),
            actor: "operator-007".to_owned(),
            action: "mission.resume".to_owned(),
            operation: operation.to_owned(),
            resource: Some(resource.to_owned()),
            target: "mission-g".to_owned(),
            at,
        }
    }

    fn audit_ids(page: &serde_json::Value) -> Vec<String> {
        ids(page)
            .into_iter()
            .filter(|id| id.starts_with("audit:"))
            .collect()
    }

    #[tokio::test]
    async fn a_timeline_page_reads_only_its_operations_audit_past_the_store_cap() {
        let served = served().await;
        for (id, at) in [("g-1", 10.0), ("g-2", 11.0), ("g-3", 12.0)] {
            served
                .registry
                .record_audit(&audit(id, "G", "operation:G", at))
                .unwrap();
        }
        // Five newer records of another Operation, and the store keeps only its newest six.
        for index in 0..5 {
            served
                .registry
                .record_audit(&audit(
                    &format!("l-{index}"),
                    "L",
                    "operation:L",
                    100.0 + f64::from(index),
                ))
                .unwrap();
        }
        let mut limits = (*served.registry.limits()).clone();
        limits.audit.records = ai6::Limit::at(6);
        served.registry.set_limits(limits);

        let viewed = page(&served, &served.viewer, "").await;
        // Only the Operation's own records, and the answer says the store was read in part.
        assert_eq!(audit_ids(&viewed), ["audit:g-3"], "{viewed}");
        assert_eq!(
            viewed["gaps"],
            serde_json::json!([{"source": "audit:operation:G", "status": "cut"}]),
            "{viewed}"
        );
    }

    #[tokio::test]
    async fn a_failed_audit_source_is_named_not_empty() {
        let served = served().await;
        served
            .registry
            .record_audit(&audit("g-1", "G", "operation:G", 10.0))
            .unwrap();
        served
            .registry
            .record_event(
                &TimelineEvent::new("lifecycle", "working", "G", 20.0).mission("mission-g"),
            )
            .unwrap();
        // The audit log becomes unreadable: a file stands where its directory was.
        let audit_path = served.directory.path().join("audit");
        std::fs::remove_dir_all(&audit_path).unwrap();
        std::fs::write(&audit_path, b"not a directory").unwrap();

        let viewed = page(&served, &served.viewer, "").await;
        assert_eq!(
            ids(&viewed).len(),
            1,
            "what could be read is still shown: {viewed}"
        );
        assert_eq!(
            viewed["gaps"],
            serde_json::json!([{"source": "audit:operation:G", "status": "unavailable"}]),
            "{viewed}"
        );
    }

    #[tokio::test]
    async fn a_scan_that_stops_early_continues_from_where_it_stopped() {
        let mut unex = ai6::UnexLimits::default();
        unex.timeline.audit_scan = ai6::Limit::at(3);
        let served = crate::controls::tests::served_with_unex(
            crate::controls::tests::ROLES,
            None,
            Some(unex),
        )
        .await;
        for (id, at) in [("g-1", 10.0), ("g-2", 11.0), ("g-3", 12.0)] {
            served
                .registry
                .record_audit(&audit(id, "G", "operation:G", at))
                .unwrap();
        }
        // Four newer records that cross into G from another Operation: read, not shown.
        for index in 0..4 {
            served
                .registry
                .record_audit(&audit(
                    &format!("x-{index}"),
                    "L",
                    "operation:G",
                    100.0 + f64::from(index),
                ))
                .unwrap();
        }
        let mut seen = Vec::new();
        let mut query = String::new();
        let mut pages = 0;
        loop {
            let current = page(&served, &served.viewer, &query).await;
            pages += 1;
            if pages == 1 {
                assert!(audit_ids(&current).is_empty(), "{current}");
                assert!(current["next_cursor"].is_string(), "{current}");
            }
            seen.extend(audit_ids(&current));
            match current["next_cursor"].as_str() {
                Some(cursor) => query = format!("?cursor={cursor}"),
                None => break,
            }
            assert!(pages < 10, "the cursor does not advance");
        }
        assert_eq!(seen, ["audit:g-3", "audit:g-2", "audit:g-1"]);
    }
}
