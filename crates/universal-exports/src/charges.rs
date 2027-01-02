//! What a person may read of charges: which exist, who keeps each and where it runs, when it last
//! woke, and its logbook.
//!
//! `GET /v1/user/charges` lists every charge the person may see: M's with `config.read` on
//! `config:charge`, an Operation's with `mission.read` there, a Station's with `station.read`
//! there (or `charge.converse` on any of them). It also says what the person may do with each, so
//! a client shows only the controls they hold. `GET /v1/user/charges/{scope}` adds the logbook
//! and needs `charge.converse`, since the logbook is what attaching replays. Both read the
//! Registry and the roster and are not audited, as the roster's reads are not.

use crate::{ApiError, Gateway, bearer, resolve_user, resource_action_allowed, unix_timestamp};
use ai6::directorates::m::charges::{
    ChargeDefinition, ChargeScope, EVERY_STATION_SCOPE, coverage_gaps,
};
use ai6::directorates::registry::charges::{
    ChargeDay, ChargeLogEntry, ChargeRecord, TURN_WINDOW_SECS,
};
use ai6::directorates::registry::ledgers::{ConversationPage, charge_ledger};
use ai6::directorates::registry::runs::RanOn;
use ai6::wire::charges::{
    ChargeConversation, ChargeMessage, LastMessage, WaitingMessage, WakeAnswer, WakeBlocked,
    WakeStage, WakeState, WakeView,
};
use ai6::{ConfigRecord, ConfigScope, Person, StoredRecord};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How a charge's Agent reaches its model, from the roster.
#[derive(Serialize, Deserialize)]
pub(crate) struct RouteView {
    /// The handler of the first route, or of the Agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    handler: Option<String>,
    /// The model the first route, or the Agent, names.
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    /// How many routes the Agent has.
    routes: usize,
}

/// One charge as a person sees it.
#[derive(Serialize, Deserialize)]
pub(crate) struct ChargeView {
    /// `m`, `operation:<codename>` or `station:<id>`.
    scope: String,
    /// The Agent that keeps it: the claim's, else the roster's.
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<RouteView>,
    /// The roster revision and route (handler, model, pool) of the Run that took its last turn;
    /// absent until a turn ran, or for a record from before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ran_on: Option<RanOn>,
    /// Whether the roster has a record for it.
    configured: bool,
    /// The scope of the charge above that keeps an Operation with no record of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept_by: Option<String>,
    /// The Station that holds its lease, while the lease is live.
    #[serde(skip_serializing_if = "Option::is_none")]
    station: Option<String>,
    /// Whether a Station holds its lease now: with none, nothing runs it.
    held: bool,
    /// When the holder's lease lapses, as Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    lease_expires: Option<f64>,
    /// When it last woke, as Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_wake: Option<f64>,
    /// When its next timer wake is due, as Unix seconds; absent when it has no timer.
    #[serde(skip_serializing_if = "Option::is_none")]
    next_wake: Option<f64>,
    /// Tokens its conversation held at its last turn, an upper bound; the Station starts a fresh
    /// Run with its logbook once this reaches the compaction setting.
    #[serde(skip_serializing_if = "Option::is_none")]
    context_tokens: Option<u64>,
    /// What its turns took, a UTC day each, oldest first; the Station keeps the last days.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    spent: Vec<ChargeDay>,
    /// What the last turn recorded: what woke it and the start of what it said.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_turn: Option<String>,
    /// The last thing it answered this person, for one who may talk to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_message: Option<LastMessage>,
    /// Why a message sent now would wait; absent when nothing stops its turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blocked: Option<WakeBlocked>,
    /// How the last turn ended (`completed`, `failed: why`, `limit`, `timed out`...), read from
    /// what it recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_ended: Option<String>,
    /// Whether a turn is under way now: it began under a lease that is still live.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    running: bool,
    /// Turns it began in the last hour.
    turns_last_hour: usize,
    /// Whether the person may attach to it, type and answer.
    can_converse: bool,
    /// Whether the person may interrupt its turn.
    can_interrupt: bool,
    /// Messages queued for its Agent that no turn has taken yet, counted up to the Registry's
    /// Cable page; absent when none wait.
    #[serde(default, skip_serializing_if = "is_zero")]
    pending_messages: u64,
    /// Whether more than `pending_messages` wait: the count stops at the Cable page.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pending_messages_more: bool,
    /// Whether a person has acknowledged the failure of its last turn.
    #[serde(skip)]
    acknowledged: bool,
    /// Whether no record keeps it although M and every Station must have a charge: no `m`, or
    /// a Station with neither `station:<id>` nor the `station:*` template.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    missing: bool,
    /// For a charge that is missing or cannot start, why: the Station's own words when it
    /// reported them in its check-in, else what the roster lacks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    why: Option<String>,
    /// Whether this Station has no `station:<id>` record and is kept by the `station:*`
    /// template.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    from_template: bool,
    /// For an Operation's charge: the approvals a person signed that no step has taken up and
    /// the charge has not answered, each with the wakes that passed it by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unconsumed_approvals: Vec<ApprovalView>,
    /// The wakes asked for that wait, and the recent ones a Station took with the turn each
    /// started, oldest first; a waiting one says why it has not been taken.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    wakes: Vec<WakeView>,
}

/// Why a wake asked for now would not be taken, the first reason that is true: no Station holds the
/// charge (no record), its holder's lease lapsed, its Agent cannot start (`unstartable` is what the
/// Station or the roster says, or the charge is backing off after failed turns), or the hour's
/// turns are used up. `None` when nothing stops the Station that holds it from taking it.
fn blocked_by(
    record: Option<&ChargeRecord>,
    agent: Option<&str>,
    unstartable: Option<&str>,
    limit: ai6::Limit,
    now: f64,
) -> Option<WakeBlocked> {
    let Some(record) = record else {
        return Some(WakeBlocked::NoStation);
    };
    if record.lease_expires <= now {
        return Some(WakeBlocked::LeaseLapsed {
            station: record.station.clone(),
            expired_at: record.lease_expires,
        });
    }
    let agent = agent.map(str::to_owned);
    if let Some(why) = unstartable {
        return Some(WakeBlocked::AgentCannotStart {
            agent,
            why: why.to_owned(),
            retry_after: None,
        });
    }
    if let Some(failing) = record
        .failing
        .as_ref()
        .filter(|failing| failing.retry_after > now)
    {
        return Some(WakeBlocked::AgentCannotStart {
            agent,
            why: failing.reason.clone(),
            retry_after: Some(failing.retry_after),
        });
    }
    let since = now - TURN_WINDOW_SECS;
    let mut recent: Vec<f64> = record
        .turns
        .iter()
        .copied()
        .filter(|at| *at > since)
        .collect();
    recent.sort_by(f64::total_cmp);
    let used = recent.len() as u64;
    if limit.allows(used + 1) {
        return None;
    }
    // The turn that frees room is the one that began `used - limit` places from the oldest.
    let free = limit.get().map_or(0, |limit| (used - limit) as usize);
    Some(WakeBlocked::TurnsUsed {
        used,
        limit: limit.get().unwrap_or(used),
        next_at: recent.get(free).map_or(now, |at| at + TURN_WINDOW_SECS),
    })
}

/// The wakes of `record`: those that wait, each with why `blocked` has not let a Station take it, and
/// those a Station took with the turn each started.
fn wakes_of(record: Option<&ChargeRecord>, blocked: Option<&WakeBlocked>) -> Vec<WakeView> {
    let Some(record) = record else {
        return Vec::new();
    };
    record
        .taken
        .iter()
        .chain(record.controls.iter())
        .filter(|control| !control.message)
        .map(|control| WakeView {
            id: control.id.clone(),
            by: control.by.clone(),
            at: control.at,
            restart: control.restart,
            stage: if control.is_taken() {
                WakeStage::Started
            } else {
                WakeStage::Waiting
            },
            taken_at: control.taken_at,
            taken_by: control.taken_by.clone(),
            turn_at: control.turn_at,
            run: control.run.clone(),
            blocked: blocked.filter(|_| !control.is_taken()).cloned(),
        })
        .collect()
}

/// An approval a person signed that no charge has acted on.
#[derive(Serialize, Deserialize)]
pub(crate) struct ApprovalView {
    /// The approval request's ID.
    request: String,
    /// The Mission it is for.
    mission: String,
    /// The charge's turns that passed it by.
    wakes: u32,
    /// When it lapses, as Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<f64>,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

/// How many Cables wait for `agent` as a whole, and whether the Registry's page cut the count.
async fn pending_messages(gateway: &Gateway, agent: Option<&str>) -> (u64, bool) {
    let (Some(registry), Some(agent)) = (gateway.registry.clone(), agent.map(str::to_owned)) else {
        return (0, false);
    };
    tokio::task::spawn_blocking(move || {
        let page = registry.limits().cables.page.or_max();
        let waiting = registry.cable_inbox(&agent, None, page, None).ok()?;
        let count = waiting
            .iter()
            .filter(|cable| {
                cable.recipients().iter().any(|recipient| {
                    recipient.agent() == agent
                        && recipient.run_id().is_none()
                        && recipient.state()
                            == ai6::directorates::registry::cables::CableState::Queued
                })
            })
            .count() as u64;
        Some((count, waiting.len() >= page))
    })
    .await
    .ok()
    .flatten()
    .unwrap_or((0, false))
}

/// A charge's view with its logbook, oldest first.
#[derive(Serialize)]
pub(crate) struct ChargeDetail {
    #[serde(flatten)]
    charge: ChargeView,
    logbook: Vec<ChargeLogEntry>,
}

/// What a scope's actions are held on: the action that shows it, the resource, and the action
/// that interrupts its turn.
fn rights(scope: &str) -> Option<(&'static str, String, &'static str)> {
    Some(match scope.parse::<ChargeScope>().ok()? {
        ChargeScope::M => (
            "config.read",
            "config:charge".to_owned(),
            "station.configure",
        ),
        ChargeScope::Operation(operation) => (
            "mission.read",
            crate::tree::operation_resource(&operation),
            "mission.control",
        ),
        ChargeScope::Station(station) => (
            "station.read",
            format!("station:{station}"),
            "station.configure",
        ),
        ChargeScope::EveryStation => (
            "config.read",
            "config:charge".to_owned(),
            "station.configure",
        ),
        _ => return None,
    })
}

async fn holds(gateway: &Gateway, person: &Person, resource: &str, action: &'static str) -> bool {
    resource_action_allowed(gateway, person.clone(), resource.to_owned(), action)
        .await
        .unwrap_or(false)
}

/// The roster's records of a family, by key; empty when the gateway serves no roster.
async fn roster_of(gateway: &Gateway, record: ConfigRecord) -> Vec<(String, StoredRecord)> {
    let Some(source) = gateway.roster.clone() else {
        return Vec::new();
    };
    tokio::task::spawn_blocking(move || source.definitions(record, &ConfigScope::Global))
        .await
        .ok()
        .and_then(Result::ok)
        .map(|definitions| definitions.records.into_iter().collect())
        .unwrap_or_default()
}

fn route_of(agent: &StoredRecord) -> RouteView {
    use ai6::guatiao::{List, Map, TryAsRef, Value};
    fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
        TryAsRef::<Map>::try_as_ref(value).and_then(|table| table.get(key))
    }
    let routes = agent.get("route").and_then(TryAsRef::<List>::try_as_ref);
    let first = routes.and_then(|routes| routes.first());
    let text = |key: &str| {
        first
            .and_then(|first| member(first, key))
            .or_else(|| agent.get(key))
            .and_then(TryAsRef::<str>::try_as_ref)
            .map(str::to_owned)
    };
    RouteView {
        handler: text("handler"),
        model: text("model"),
        routes: routes.map_or(1, |routes| routes.len()),
    }
}

/// Whether the newest word on how its turns went is a person's acknowledgement.
fn acknowledged(record: &ChargeRecord) -> bool {
    record
        .logbook
        .iter()
        .rev()
        .find(|entry| entry.kind == "turn" || entry.kind == "acknowledged")
        .is_some_and(|entry| entry.kind == "acknowledged")
}

fn last_turn(record: &ChargeRecord) -> Option<String> {
    record
        .logbook
        .iter()
        .rev()
        .find(|entry| entry.kind == "turn")
        .map(|entry| entry.text.clone())
}

/// The last thing `record`'s charge answered `person`, as its logbook keeps it.
fn last_message(record: &ChargeRecord, person: &str) -> Option<LastMessage> {
    let entry = record
        .logbook
        .iter()
        .rev()
        .find(|entry| entry.kind == "prompt" && entry.person.as_deref() == Some(person))?;
    let text = match entry.text.split_once(". It said: ") {
        Some((_, said)) => said.to_owned(),
        None => match turn_ended(&entry.text) {
            Some(ended) => format!("The turn ended {ended}"),
            None => "It could not answer".to_owned(),
        },
    };
    Some(LastMessage { at: entry.at, text })
}

/// How a turn ended, from the line the Station logs for it: `woke for X; the turn ended Y. It
/// said: ...`.
fn turn_ended(text: &str) -> Option<String> {
    let (_, rest) = text.split_once("the turn ended ")?;
    let ended = rest
        .split_once(". It said: ")
        .map_or(rest, |(ended, _)| ended);
    let ended = ended.trim();
    (!ended.is_empty()).then(|| ended.to_owned())
}

/// Something wrong with a charge that a person should hear about.
pub(crate) struct Trouble {
    /// `charge_failed`, `charge_lapsed` or `charge_missing`.
    pub(crate) kind: &'static str,
    /// What the charge did, after its name.
    pub(crate) title: String,
    pub(crate) detail: String,
    /// When it began, as Unix seconds.
    pub(crate) since: Option<f64>,
}

impl ChargeView {
    /// The charge without how its Agent reaches its model, for a listing that names the page instead.
    pub(crate) fn without_route(mut self) -> Self {
        self.route = None;
        self
    }

    /// `m`, `operation:<codename>` or `station:<id>`.
    pub(crate) fn scope(&self) -> &str {
        &self.scope
    }

    /// What a person calls it.
    pub(crate) fn label(&self, names: &std::collections::BTreeMap<String, String>) -> String {
        match self.scope.split_once(':') {
            Some(("operation", id)) => {
                format!(
                    "Charge of Operation {}",
                    crate::attention::called(names, id)
                )
            }
            Some(("station", id)) => format!("Charge of Station {id}"),
            _ => "M's charge".to_owned(),
        }
    }

    /// What is wrong with it: its last turn ended failed, or no Station holds its lease any more.
    /// A charge never claimed has no lease to lapse.
    pub(crate) fn trouble(&self) -> Vec<Trouble> {
        let mut found = Vec::new();
        if self.missing {
            found.push(Trouble {
                kind: "charge_missing",
                title: "is missing".to_owned(),
                detail: self
                    .why
                    .clone()
                    .map_or_else(|| "No record keeps it.".to_owned(), |why| plain(&why)),
                since: None,
            });
        }
        if let Some(ended) = self
            .last_ended
            .as_deref()
            .filter(|e| e.starts_with("failed") && !self.acknowledged)
        {
            found.push(Trouble {
                kind: "charge_failed",
                title: "failed its last turn".to_owned(),
                detail: format!("The last turn ended {}.", plain(ended)),
                since: self.last_wake,
            });
        }
        if !self.held
            && let Some(expired) = self.lease_expires
        {
            found.push(Trouble {
                kind: "charge_lapsed",
                title: "has no Station holding it".to_owned(),
                detail: "Its lease lapsed, so nothing runs it until a Station claims it."
                    .to_owned(),
                since: Some(expired),
            });
        }
        found
    }
}

/// One line, with no control characters.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

struct Sources {
    /// Every Station that has checked in, with what it reported of how its charges stand.
    stations: Vec<(String, Vec<ai6::wire::ChargeCoverage>)>,
    /// The scopes M and every known Station need and the roster does not give; empty when the
    /// gateway serves no roster to judge.
    gaps: Vec<String>,
    /// Each Operation a charge above keeps, by its scope, with that charge's scope.
    kept: BTreeMap<String, String>,
    records: Vec<ChargeRecord>,
    configured: Vec<(String, StoredRecord)>,
    agents: Vec<(String, StoredRecord)>,
    now: f64,
}

/// The scope of each Operation that a charge above keeps, with that charge's scope.
fn kept_scopes(roster: &ai6::Roster) -> BTreeMap<String, String> {
    let scope = |operation: &str| format!("operation:{operation}");
    roster
        .operations()
        .filter_map(|operation| {
            let keeper = roster.charge_keeper(&operation.id)?;
            (keeper != operation.id).then(|| (scope(&operation.id), scope(keeper)))
        })
        .collect()
}

async fn sources(gateway: &Gateway) -> Result<Sources, ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let records = tokio::task::spawn_blocking(move || registry.charges())
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    let lister = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let stations: Vec<(String, Vec<ai6::wire::ChargeCoverage>)> =
        tokio::task::spawn_blocking(move || lister.stations(std::time::Duration::MAX))
            .await
            .map_err(|_| ApiError::internal())?
            .map(|records| {
                records
                    .into_iter()
                    .map(|record| {
                        let coverage = record.check_in().charge_coverage.clone();
                        (record.station().to_owned(), coverage)
                    })
                    .collect()
            })
            .unwrap_or_default();
    let configured = roster_of(gateway, ConfigRecord::Charge).await;
    let gaps = if gateway.roster.is_some() {
        coverage_gaps(
            configured.iter().map(|(key, _)| key.as_str()),
            stations.iter().map(|(station, _)| station.as_str()),
        )
    } else {
        Vec::new()
    };
    let source = gateway.roster.clone();
    let kept = tokio::task::spawn_blocking(move || {
        let roster = source.as_deref().and_then(crate::roster::roster_of);
        roster
            .map(|roster| kept_scopes(&roster))
            .unwrap_or_default()
    })
    .await
    .map_err(|_| ApiError::internal())?;
    Ok(Sources {
        stations,
        gaps,
        kept,
        records,
        configured,
        agents: roster_of(gateway, ConfigRecord::Agent).await,
        now: unix_timestamp()?,
    })
}

/// The view of `scope` for `person`, with its record, or `None` when they may not see it.
async fn view(
    gateway: &Gateway,
    person: &Person,
    sources: &Sources,
    scope: &str,
) -> Option<(ChargeView, Option<ChargeRecord>)> {
    let (read, resource, control) = rights(scope)?;
    let can_converse = holds(gateway, person, &resource, "charge.converse").await;
    if !can_converse && !holds(gateway, person, &resource, read).await {
        return None;
    }
    let can_interrupt = can_converse && holds(gateway, person, &resource, control).await;
    let record = sources
        .records
        .iter()
        .find(|record| record.scope == scope)
        .cloned();
    let configured = sources.configured.iter().find(|(key, _)| key == scope);
    let template = scope
        .strip_prefix("station:")
        .filter(|station| *station != "*" && configured.is_none())
        .filter(|station| sources.stations.iter().any(|(known, _)| known == station))
        .and_then(|_| {
            sources
                .configured
                .iter()
                .find(|(key, _)| key == EVERY_STATION_SCOPE)
        });
    let missing = configured.is_none() && sources.gaps.iter().any(|gap| gap == scope);
    let reported = sources
        .stations
        .iter()
        .flat_map(|(_, coverage)| coverage)
        .find(|cover| {
            cover.scope == scope
                && matches!(
                    cover.state,
                    ai6::wire::CoverageState::Missing | ai6::wire::CoverageState::Unstartable
                )
        })
        .map(|cover| cover.why.clone())
        .filter(|why| !why.is_empty());
    let why = if missing {
        Some(reported.unwrap_or_else(|| match scope {
            "m" => "M has no charge record.".to_owned(),
            _ => format!("There is no `{scope}` record and no `{EVERY_STATION_SCOPE}` template."),
        }))
    } else {
        reported
    };
    let agent = record
        .as_ref()
        .map(|record| record.agent.clone())
        .or_else(|| {
            configured
                .or(template)
                .and_then(|(_, definition)| definition.get_str("agent"))
                .map(str::to_owned)
        });
    let route = agent.as_ref().and_then(|agent| {
        sources
            .agents
            .iter()
            .find(|(key, _)| key == agent)
            .map(|(_, definition)| route_of(definition))
    });
    let held = record
        .as_ref()
        .is_some_and(|record| record.lease_expires > sources.now);
    let (pending, more) = pending_messages(gateway, agent.as_deref()).await;
    let limit = configured
        .or(template)
        .and_then(|(_, definition)| definition.read::<ChargeDefinition>().ok())
        .map_or(
            ChargeDefinition::DEFAULTS.max_turns_per_hour,
            |definition| definition.max_turns_per_hour,
        );
    let blocked = blocked_by(
        record.as_ref(),
        agent.as_deref(),
        why.as_deref(),
        limit,
        sources.now,
    );
    let view = ChargeView {
        scope: scope.to_owned(),
        agent,
        route,
        ran_on: record.as_ref().and_then(|record| record.ran_on.clone()),
        configured: configured.is_some(),
        kept_by: sources.kept.get(scope).cloned(),
        station: record
            .as_ref()
            .filter(|_| held)
            .map(|record| record.station.clone()),
        held,
        lease_expires: record.as_ref().map(|record| record.lease_expires),
        last_wake: record.as_ref().and_then(|record| record.last_wake),
        next_wake: record.as_ref().and_then(|record| record.next_wake),
        context_tokens: record.as_ref().and_then(|record| record.context_tokens),
        spent: record
            .as_ref()
            .map(|record| record.spent.clone())
            .unwrap_or_default(),
        last_ended: record
            .as_ref()
            .and_then(last_turn)
            .as_deref()
            .and_then(turn_ended),
        last_turn: record.as_ref().and_then(last_turn),
        last_message: record
            .as_ref()
            .filter(|_| can_converse)
            .and_then(|record| last_message(record, &person.id)),
        blocked: message_blocked(blocked.clone()),
        running: held
            && record
                .as_ref()
                .is_some_and(|record| record.running_since.is_some()),
        turns_last_hour: record.as_ref().map_or(0, |record| {
            record.turns_since(sources.now - TURN_WINDOW_SECS)
        }),
        can_converse,
        can_interrupt,
        pending_messages: pending,
        pending_messages_more: more,
        acknowledged: record.as_ref().is_some_and(acknowledged),
        missing,
        why,
        unconsumed_approvals: record
            .as_ref()
            .map(|record| {
                record
                    .approvals
                    .iter()
                    .filter(|approval| !approval.answered)
                    .map(|approval| ApprovalView {
                        request: approval.request.clone(),
                        mission: approval.mission.clone(),
                        wakes: approval.wakes,
                        expires_at: approval.expires_at,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        from_template: template.is_some(),
        wakes: wakes_of(record.as_ref(), blocked.as_ref()),
    };
    Some((view, record))
}

/// `GET /v1/user/charges`: the charges the person may see, configured or running.
pub(crate) async fn list(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<Vec<ChargeView>>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let sources = sources(&gateway).await?;
    let mut scopes: Vec<String> = sources
        .records
        .iter()
        .map(|record| record.scope.clone())
        .chain(sources.configured.iter().map(|(key, _)| key.clone()))
        .chain(sources.gaps.iter().cloned())
        .chain(sources.kept.keys().cloned())
        .chain(
            sources
                .configured
                .iter()
                .any(|(key, _)| key == EVERY_STATION_SCOPE)
                .then(|| sources.stations.iter())
                .into_iter()
                .flatten()
                .map(|(station, _)| format!("station:{station}")),
        )
        .collect();
    scopes.sort();
    scopes.dedup();
    let mut charges = Vec::new();
    for scope in scopes {
        if let Some((view, _)) = view(&gateway, &person, &sources, &scope).await {
            charges.push(view);
        }
    }
    Ok(Json(charges))
}

/// `GET /v1/user/charges/{scope}`: one charge with its logbook; needs `charge.converse` on it.
pub(crate) async fn show(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(scope): Path<String>,
) -> Result<Json<ChargeDetail>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let sources = sources(&gateway).await?;
    let Some((view, record)) = view(&gateway, &person, &sources, &scope).await else {
        return Err(ApiError::not_found());
    };
    if !view.can_converse {
        return Err(ApiError::forbidden());
    }
    Ok(Json(ChargeDetail {
        charge: view,
        logbook: record.map(|record| record.logbook).unwrap_or_default(),
    }))
}

/// A person who holds the control of a charge's scope, whose act on it is audited: the one who
/// acts, and the Registry the act goes to.
struct Controller {
    person: Person,
    registry: std::sync::Arc<dyn ai6::directorates::registry::backend::RegistryBackend>,
}

/// Resolves the caller, checks that they see the charge `scope` and hold `charge.converse` and the
/// control that interrupts its turn, and records `action` in the audit log before anything is
/// done.
async fn controller(
    gateway: &Gateway,
    headers: &HeaderMap,
    scope: &str,
    action: &str,
) -> Result<Controller, ApiError> {
    let person = resolve_user(gateway, bearer(headers)?).await?;
    let current = sources(gateway).await?;
    let Some((own, _)) = view(gateway, &person, &current, scope).await else {
        return Err(ApiError::not_found());
    };
    if !own.can_interrupt {
        return Err(ApiError::forbidden());
    }
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let (rights_resource, operation) = match scope.parse::<ChargeScope>() {
        Ok(ChargeScope::Operation(operation)) => {
            (crate::tree::operation_resource(&operation), operation)
        }
        Ok(ChargeScope::Station(station)) => (format!("station:{station}"), String::new()),
        _ => ("config:charge".to_owned(), String::new()),
    };
    let record = ai6::AuditRecord {
        id: uuid::Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: action.to_owned(),
        operation,
        resource: Some(rights_resource),
        target: scope.to_owned(),
        at: unix_timestamp()?,
    };
    let audited = registry.clone();
    tokio::task::spawn_blocking(move || audited.record_audit(&record))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(Controller { person, registry })
}

/// `POST /v1/user/charges/{scope}/acknowledge`: records that the person saw the charge fail its
/// last turns, which ends its 'failed its last turn' attention item and the Station's count of
/// failures. Needs `charge.converse` and the control that interrupts its turn; audited before it
/// is recorded.
pub(crate) async fn acknowledge(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(scope): Path<String>,
) -> Result<Json<ChargeView>, ApiError> {
    let Controller { person, registry } =
        controller(&gateway, &headers, &scope, "charge.acknowledge").await?;
    let (by, target) = (crate::actor_of(&person), scope.clone());
    tokio::task::spawn_blocking(move || registry.acknowledge_charge(&target, &by))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::not_found())?;
    let current = sources(&gateway).await?;
    let (shown, _) = view(&gateway, &person, &current, &scope)
        .await
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(shown))
}

/// `POST /v1/user/charges/{scope}/wake`: asks the Station that holds the charge to run its next
/// turn now, as if its timer had fired. A turn already running is reported and no second one is
/// asked for. Needs `charge.converse` and the control that interrupts its turn, as
/// [`acknowledge`] does; audited before it is recorded, naming who asked.
pub(crate) async fn wake(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(scope): Path<String>,
) -> Result<Json<WakeAnswer>, ApiError> {
    use ai6::directorates::registry::charges::ChargeWake;

    let Controller { person, registry } =
        controller(&gateway, &headers, &scope, "charge.wake").await?;
    let (by, target) = (crate::actor_of(&person), scope.clone());
    let woken = tokio::task::spawn_blocking(move || registry.wake_charge_now(&target, &by))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::not_found())?;
    let current = sources(&gateway).await?;
    let held = current
        .records
        .iter()
        .any(|record| record.scope == scope && record.lease_expires > current.now);
    let (state, control, running_since) = match woken {
        ChargeWake::Requested(control) => (WakeState::Requested, Some(control.id), None),
        ChargeWake::Pending(control) => (WakeState::Pending, Some(control.id), None),
        ChargeWake::Running { since } => (WakeState::Running, None, Some(since)),
        _ => return Err(ApiError::internal()),
    };
    let blocked = match (&control, view(&gateway, &person, &current, &scope).await) {
        (Some(id), Some((shown, _))) => shown
            .wakes
            .into_iter()
            .find(|wake| &wake.id == id)
            .and_then(|wake| wake.blocked),
        _ => None,
    };
    Ok(Json(WakeAnswer {
        scope,
        state,
        control,
        running_since,
        held,
        blocked,
    }))
}

/// `POST /v1/user/charges/{scope}/messages`: keeps what the person says for the Station that runs
/// the charge now or next, which takes it as a turn of its own, as it does a prompt typed on the
/// attach socket. It needs what that prompt needs, `charge.converse`, and is audited as one before
/// it is kept; the audit never holds what was said. `409` for a charge no Station ever took up,
/// which has nowhere to keep it.
pub(crate) async fn send(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(scope): Path<String>,
    Json(ChargeMessage { text }): Json<ChargeMessage>,
) -> Result<Json<WakeAnswer>, ApiError> {
    use ai6::directorates::registry::charges::ChargeError;

    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let current = sources(&gateway).await?;
    let Some((own, record)) = view(&gateway, &person, &current, &scope).await else {
        return Err(ApiError::not_found());
    };
    if !own.can_converse {
        return Err(ApiError::forbidden());
    }
    let limits = &gateway.config.unex().attach;
    if text.trim().is_empty() || !limits.prompt_bytes.allows(text.len()) {
        return Err(ApiError::refused(
            StatusCode::BAD_REQUEST,
            "A message is not blank and fits the limit.".to_owned(),
        ));
    }
    let unkept = || {
        ApiError::refused(
            StatusCode::CONFLICT,
            "No Station has taken this charge up yet, so nothing can hold a message for it."
                .to_owned(),
        )
    };
    if record.is_none() {
        return Err(unkept());
    }
    crate::run_attach::audit_message(&gateway, &person, &scope).await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let (by, target) = (person.id.clone(), scope.clone());
    let control =
        tokio::task::spawn_blocking(move || registry.send_charge_message(&target, &by, &text))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|error| match error {
                ChargeError::NotFound => unkept(),
                ChargeError::Io(error) if error.kind() == std::io::ErrorKind::InvalidInput => {
                    ApiError::refused(StatusCode::BAD_REQUEST, error.to_string())
                }
                _ => ApiError::unavailable(),
            })?;
    Ok(Json(WakeAnswer {
        scope,
        state: WakeState::Requested,
        control: Some(control.id),
        running_since: None,
        held: own.held,
        blocked: own.blocked,
    }))
}

/// Why a message waits: an hour whose turns are used, and the wait after a failed turn, hold back
/// the charge's own wakes only.
fn message_blocked(blocked: Option<WakeBlocked>) -> Option<WakeBlocked> {
    blocked.filter(|blocked| {
        !matches!(
            blocked,
            WakeBlocked::TurnsUsed { .. }
                | WakeBlocked::AgentCannotStart {
                    retry_after: Some(_),
                    ..
                }
        )
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConversationQuery {
    /// The `before` of the page after the one asked for; the newest page when absent.
    before: Option<u64>,
}

/// `GET /v1/user/charges/{scope}/conversation[?before=LINE]`: one page of the turns this person
/// began in the charge's Runs, from the Run ledger of its Operation, with their messages that wait.
/// It needs `charge.converse`, as attaching does, and never holds another person's turn or a wake.
/// A charge of M or of a Station keeps no ledger, so its pages hold only what waits.
pub(crate) async fn conversation(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(scope): Path<String>,
    Query(ConversationQuery { before }): Query<ConversationQuery>,
) -> Result<Json<ChargeConversation>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let current = sources(&gateway).await?;
    let Some((own, record)) = view(&gateway, &person, &current, &scope).await else {
        return Err(ApiError::not_found());
    };
    if !own.can_converse {
        return Err(ApiError::forbidden());
    }
    let page = match scope.parse::<ChargeScope>() {
        Ok(ChargeScope::Operation(operation)) => {
            let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
            let turns = gateway.config.unex().attach.conversation_turns;
            let (key, who) = (charge_ledger(&scope), person.id.clone());
            tokio::task::spawn_blocking(move || {
                registry
                    .run_ledger(&key)
                    .ok()?
                    .filter(|ledger| ledger.operation == operation)
                    .map_or_else(
                        || Some(ConversationPage::default()),
                        |ledger| ledger.conversation(&who, before, turns).ok(),
                    )
            })
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::internal)?
        }
        _ => ConversationPage::default(),
    };
    let waiting = record
        .filter(|_| before.is_none())
        .map(|record| record.controls)
        .unwrap_or_default()
        .into_iter()
        .filter(|control| control.message && !control.is_taken() && control.by == person.id)
        .map(|control| WaitingMessage {
            id: control.id,
            at: control.at,
            text: control.note.text().unwrap_or_default().to_owned(),
        })
        .collect();
    Ok(Json(ChargeConversation {
        scope,
        frames: page.frames,
        before: page.before,
        waiting,
        blocked: own.blocked,
    }))
}

/// `POST /v1/user/charges/{scope}/restart`: asks the Station that holds the charge to end its
/// standing Run and take its next turn in a fresh one with its logbook. Gated as [`wake`] is
/// (`charge.converse` and the scope's control) and audited, naming who asked, before it is
/// recorded. A turn under way is never cut: the restart is `requested` and taken when it ends; one
/// already waiting is `pending`.
pub(crate) async fn restart(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(scope): Path<String>,
) -> Result<Json<WakeAnswer>, ApiError> {
    use ai6::directorates::registry::charges::ChargeWake;

    let Controller { person, registry } =
        controller(&gateway, &headers, &scope, "charge.restart").await?;
    let (by, target) = (crate::actor_of(&person), scope.clone());
    let asked = tokio::task::spawn_blocking(move || registry.restart_charge(&target, &by))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::not_found())?;
    let current = sources(&gateway).await?;
    let (held, running_since) = current
        .records
        .iter()
        .find(|record| record.scope == scope)
        .map_or((false, None), |record| {
            (
                record.lease_expires > current.now,
                record
                    .running_since
                    .filter(|_| record.lease_expires > current.now),
            )
        });
    let (state, control) = match asked {
        ChargeWake::Requested(control) => (WakeState::Requested, Some(control.id)),
        ChargeWake::Pending(control) => (WakeState::Pending, Some(control.id)),
        _ => return Err(ApiError::internal()),
    };
    Ok(Json(WakeAnswer {
        scope,
        state,
        control,
        running_since,
        held,
        blocked: None,
    }))
}

/// Unix seconds as an RFC 3339 time, or the number itself when it is out of range.
fn when(at: f64) -> String {
    #[allow(clippy::cast_possible_truncation)]
    time::OffsetDateTime::from_unix_timestamp(at as i64)
        .ok()
        .and_then(|time| {
            time.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| at.to_string())
}

/// A charge's report as the body of a document: what its last turn said, then its logbook.
fn report_body(scope: &str, last: Option<&str>, logbook: &[ChargeLogEntry]) -> String {
    let mut body = format!("# Report of {scope}\n\n");
    match last {
        Some(said) => body.push_str(&format!("{said}\n\n")),
        None => body.push_str("It has not reported yet.\n\n"),
    }
    if !logbook.is_empty() {
        body.push_str("## Logbook\n\n");
        for entry in logbook {
            let text = entry.text.lines().collect::<Vec<_>>().join("\n  ");
            body.push_str(&format!(
                "- {} **{}**: {text}\n",
                when(entry.at),
                entry.kind
            ));
        }
    }
    body
}

/// `GET /v1/user/charges/{scope}/document`: a charge's report as a document: what it last said
/// and its logbook as the body, where it runs and how it fared in the frontmatter. A Station's
/// report is its charge's. Needs `charge.converse` on it, as the logbook does.
pub(crate) async fn document(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(scope): Path<String>,
) -> Result<axum::response::Response, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let sources = sources(&gateway).await?;
    let Some((view, record)) = view(&gateway, &person, &sources, &scope).await else {
        return Err(ApiError::not_found());
    };
    if !view.can_converse {
        return Err(ApiError::forbidden());
    }
    let logbook = record.map(|record| record.logbook).unwrap_or_default();
    let operation = scope.strip_prefix("operation:").map(str::to_owned);
    let last = view.last_turn.clone();
    let draft = crate::documents::Draft::new("charge", operation.as_deref())
        .all_from(&view, &["can_converse", "can_interrupt", "last_turn"]);
    let document = crate::documents::compose(
        &gateway,
        person,
        draft.body(report_body(&scope, last.as_deref(), &logbook)),
    )
    .await?;
    Ok(crate::documents::respond(&headers, document))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ai6::directorates::registry::backend::*;
    use ai6::directorates::registry::charges::{ChargeFailing, ChargeLogEntry, ChargeUpdate};
    use reqwest::StatusCode;
    use serde_json::{Value, json};

    use super::{WakeBlocked, blocked_by, unix_timestamp};
    use crate::controls::tests::{Served, served_with, served_with_roster};

    /// `operator-007` converses with G's charge and controls its Missions; `viewer-007` reads G
    /// only; `reader-007` reads Station `worker` only.
    const ROLES: &str = r#"
        [role.converser]
        actions = ["charge.converse", "mission.control"]

        [role.viewer]
        actions = ["mission.read"]

        [role.looker]
        actions = ["station.read"]

        [[rule]]
        subject = "person:operator-007"
        scope = "operation:G"
        role = "converser"

        [[rule]]
        subject = "person:viewer-007"
        scope = "operation:G"
        role = "viewer"

        [[rule]]
        subject = "person:viewer-007"
        scope = "station:worker"
        role = "looker"
    "#;

    async fn get(served: &Served, token: &str, path: &str) -> reqwest::Response {
        reqwest::Client::new()
            .get(format!("{}/v1/user/charges{path}", served.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    }

    async fn served_charges() -> Served {
        let served = served_with(ROLES).await;
        for scope in ["operation:G", "station:worker", "operation:L"] {
            let record = served
                .registry
                .claim_charge(scope, "kg", "worker", Duration::from_secs(600))
                .unwrap();
            let mut update = ChargeUpdate::default();
            update.last_wake = Some(1_000.0);
            update.next_wake = Some(Some(4_600.0));
            update.context_tokens = Some(123_456);
            update.spent.input = 700;
            update.spent.cache_read = 9_000;
            update.turn_at = Some(1_000.0);
            update.ran_on = Some(ai6::directorates::registry::runs::RanOn::new(
                Some("12".to_owned()),
                ai6::RouteRef::new("claude", Some("opus".to_owned()), Some("team".to_owned())),
            ));
            update.log = vec![ChargeLogEntry::new("turn", "woke on a timer", 1_000.0)];
            served
                .registry
                .update_charge(scope, "worker", record.fence, None, update)
                .unwrap();
        }
        served
    }

    #[tokio::test]
    async fn a_person_lists_the_charges_they_may_see_with_what_they_may_do() {
        let served = served_charges().await;

        let operator: Vec<Value> = get(&served, &served.operator, "")
            .await
            .json()
            .await
            .unwrap();
        let scopes: Vec<&str> = operator
            .iter()
            .map(|c| c["scope"].as_str().unwrap())
            .collect();
        assert_eq!(scopes, ["operation:G"], "no other scope is theirs");
        let charge = &operator[0];
        assert_eq!(charge["agent"], "kg");
        assert_eq!(charge["station"], "worker");
        assert_eq!(charge["held"], true);
        assert_eq!(charge["last_wake"], 1_000.0);
        assert_eq!(charge["next_wake"], 4_600.0);
        assert_eq!(charge["context_tokens"], 123_456);
        assert_eq!(charge["spent"][0]["spent"]["input"], 700);
        assert_eq!(charge["spent"][0]["spent"]["cache_read"], 9_000);
        assert_eq!(charge["last_turn"], "woke on a timer");
        assert_eq!(
            charge["ran_on"],
            json!({"revision": "12", "route": {"handler": "claude", "model": "opus", "pool": "team"}})
        );
        assert_eq!(charge["can_converse"], true);
        assert_eq!(charge["can_interrupt"], true);

        // Reading shows a charge and offers no control.
        let viewer: Vec<Value> = get(&served, &served.viewer, "").await.json().await.unwrap();
        let scopes: Vec<&str> = viewer
            .iter()
            .map(|c| c["scope"].as_str().unwrap())
            .collect();
        assert_eq!(scopes, ["operation:G", "station:worker"]);
        assert!(viewer.iter().all(|c| c["can_converse"] == false));
        assert!(viewer.iter().all(|c| c["can_interrupt"] == false));

        let stranger = get(&served, "not-a-token", "").await;
        assert_eq!(stranger.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn the_logbook_needs_charge_converse_and_says_a_lapsed_lease_is_not_held() {
        let served = served_charges().await;
        let shown = get(&served, &served.operator, "/operation:G").await;
        assert_eq!(shown.status(), StatusCode::OK);
        let shown: Value = shown.json().await.unwrap();
        assert_eq!(shown["logbook"][0]["kind"], "turn");
        assert_eq!(shown["logbook"][0]["text"], "woke on a timer");

        assert_eq!(
            get(&served, &served.viewer, "/operation:G").await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            get(&served, &served.viewer, "/operation:L").await.status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get(&served, &served.operator, "/not-a-scope")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );

        served
            .registry
            .claim_charge("operation:G", "kg", "worker", Duration::ZERO)
            .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let lapsed: Vec<Value> = get(&served, &served.operator, "")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(lapsed[0]["held"], false);
        assert!(lapsed[0].get("station").is_none());
    }
    async fn post_acknowledge(served: &Served, token: &str, scope: &str) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!(
                "{}/v1/user/charges/{scope}/acknowledge",
                served.base
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_person_who_may_control_a_charge_acknowledges_its_failed_turns_and_it_is_audited() {
        let served = served_charges().await;
        let mut failed = ChargeUpdate::default().turn_ended(true);
        failed.log = vec![ChargeLogEntry::new(
            "turn",
            "woke for a timer; the turn ended failed: the model refused",
            2_000.0,
        )];
        served
            .registry
            .update_charge("operation:G", "worker", 1, None, failed)
            .unwrap();

        // Reading shows no control; a charge that is not theirs is not there to acknowledge.
        assert_eq!(
            post_acknowledge(&served, &served.viewer, "operation:G")
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            post_acknowledge(&served, &served.operator, "operation:L")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            served
                .registry
                .charge("operation:G")
                .unwrap()
                .unwrap()
                .failed_turns,
            1
        );

        let answer = post_acknowledge(&served, &served.operator, "operation:G").await;
        assert_eq!(answer.status(), StatusCode::OK);
        let answer: Value = answer.json().await.unwrap();
        assert_eq!(answer["scope"], "operation:G");
        let record = served.registry.charge("operation:G").unwrap().unwrap();
        assert_eq!(record.failed_turns, 0);
        assert_eq!(record.logbook.last().unwrap().kind, "acknowledged");
        let audited: Vec<_> = served
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|audit| audit.action == "charge.acknowledge")
            .collect();
        assert_eq!(audited.len(), 1);
        assert_eq!(audited[0].target, "operation:G");
    }

    async fn post_wake(served: &Served, token: &str, scope: &str) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("{}/v1/user/charges/{scope}/wake", served.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_person_who_may_control_a_charge_wakes_it_now_once_and_it_is_audited() {
        let served = served_charges().await;

        // Reading shows no control; a charge that is not theirs is not there to wake.
        assert_eq!(
            post_wake(&served, &served.viewer, "operation:G")
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            post_wake(&served, &served.operator, "operation:L")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            post_wake(&served, "not-a-token", "operation:G")
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let waiting = |served: &Served| {
            served
                .registry
                .charge("operation:G")
                .unwrap()
                .unwrap()
                .controls
        };
        assert!(waiting(&served).is_empty(), "a refused ask leaves nothing");

        let first: Value = post_wake(&served, &served.operator, "operation:G")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(first["state"], "requested");
        assert_eq!(first["held"], true);
        let waits = waiting(&served);
        assert_eq!(waits.len(), 1);
        assert_eq!(first["control"], waits[0].id.as_str());
        assert!(waits[0].note.is_empty());

        // The next ask before the Station takes the first is answered by it.
        let second: Value = post_wake(&served, &served.operator, "operation:G")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(
            (&second["state"], &second["control"]),
            (&json!("pending"), &first["control"])
        );
        assert_eq!(waiting(&served).len(), 1);

        // The Station takes it and begins the turn: a further ask is reported, never doubled.
        served
            .registry
            .update_charge(
                "operation:G",
                "worker",
                1,
                None,
                ChargeUpdate::default()
                    .took_controls(vec![waits[0].id.clone()])
                    .running(2_000.0),
            )
            .unwrap();
        let running: Value = post_wake(&served, &served.operator, "operation:G")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(running["state"], "running");
        assert_eq!(running["running_since"], 2_000.0);
        assert!(running.get("control").is_none());
        assert!(waiting(&served).is_empty());
        let listed: Vec<Value> = get(&served, &served.operator, "")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(listed[0]["running"], true);

        // Every ask is audited with who made it, the refused ones apart.
        let audited: Vec<_> = served
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|audit| audit.action == "charge.wake")
            .collect();
        assert_eq!(audited.len(), 3, "{audited:?}");
        assert!(audited.iter().all(|audit| audit.target == "operation:G"));
        assert!(audited.iter().all(|audit| !audit.actor.is_empty()));
    }

    async fn post_restart(served: &Served, token: &str, scope: &str) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("{}/v1/user/charges/{scope}/restart", served.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_person_without_the_scopes_control_is_refused_a_restart_and_it_is_audited_when_allowed()
     {
        let served = served_charges().await;
        // Reading is not controlling; a charge that is not theirs is not there to restart.
        assert_eq!(
            post_restart(&served, &served.viewer, "operation:G")
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            post_restart(&served, &served.operator, "operation:L")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            post_restart(&served, "not-a-token", "operation:G")
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let waiting = |served: &Served| {
            served
                .registry
                .charge("operation:G")
                .unwrap()
                .unwrap()
                .controls
        };
        assert!(waiting(&served).is_empty(), "a refused ask leaves nothing");
        assert!(
            served
                .registry
                .list_audit(100)
                .unwrap()
                .iter()
                .all(|audit| audit.action != "charge.restart"),
            "a refused ask is not a restart"
        );

        let first: Value = post_restart(&served, &served.operator, "operation:G")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(first["state"], "requested");
        let waits = waiting(&served);
        assert_eq!(waits.len(), 1);
        assert!(waits[0].restart, "{waits:?}");
        assert_eq!(first["control"], waits[0].id.as_str());

        // A second ask while one waits is answered by it, and a wake is a different control.
        let second: Value = post_restart(&served, &served.operator, "operation:G")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(
            (&second["state"], &second["control"]),
            (&json!("pending"), &first["control"])
        );
        let woken: Value = post_wake(&served, &served.operator, "operation:G")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(woken["state"], "requested", "a restart is not a wake");
        assert_eq!(waiting(&served).len(), 2);

        let audited: Vec<_> = served
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|audit| audit.action == "charge.restart")
            .collect();
        assert_eq!(audited.len(), 2, "{audited:?}");
        assert!(audited.iter().all(|audit| audit.target == "operation:G"));
        assert!(audited.iter().all(|audit| !audit.actor.is_empty()));
    }

    #[tokio::test]
    async fn a_charge_shows_the_messages_queued_for_its_agent_that_no_turn_has_taken() {
        use ai6::directorates::registry::cables::{
            Cable, CableDraft, CableRecipient, CableScope, CableState, CableTarget,
        };
        let served = served_charges().await;
        let listed: Vec<Value> = get(&served, &served.operator, "")
            .await
            .json()
            .await
            .unwrap();
        let agent = listed[0]["agent"].as_str().unwrap().to_owned();
        assert!(
            listed[0].get("pending_messages").is_none(),
            "none waits: {}",
            listed[0]
        );

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let send = |id: &str, to: &str| {
            let cable = Cable::try_new(
                CableDraft::new(
                    "007".into(),
                    "G".into(),
                    "worker".into(),
                    CableTarget::try_new(CableScope::Agent, Some(to.into())).unwrap(),
                    "please look at the build".into(),
                    vec![CableRecipient::try_new(to.into(), None, CableState::Queued).unwrap()],
                    id.into(),
                    id.into(),
                    now - 1.0,
                    now + 3_600.0,
                ),
                &Default::default(),
            )
            .unwrap();
            served.registry.submit_cable(&cable).unwrap();
        };
        send("cable-1", &agent);
        send("cable-2", "someone-else");
        let listed: Vec<Value> = get(&served, &served.operator, "")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(listed[0]["pending_messages"], 1, "{}", listed[0]);
        assert!(listed[0].get("pending_messages_more").is_none());
    }

    /// A gateway serving a roster that holds Agent `007` and a charge at each of `scopes`.
    async fn served_roster(scopes: &[&str]) -> (Served, crate::controls::tests::CaseDir) {
        use ai6::{ConfigProvider, ConfigRecord};
        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = std::sync::Arc::new(ai6::SqlProvider::open(&location).unwrap());
        let global = ai6::ConfigScope::Global;
        source
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &crate::rec(json!({"handler": "mock-agent", "clearance": "00"})),
            )
            .unwrap();
        for scope in scopes {
            source
                .put(
                    ConfigRecord::Charge,
                    &global,
                    scope,
                    &crate::rec(json!({"agent": "007"})),
                )
                .unwrap();
        }
        (served_with_roster(ROLES, Some(source)).await, directory)
    }

    #[tokio::test]
    async fn a_station_without_a_charge_is_listed_missing() {
        let (served, _directory) = served_roster(&["m"]).await;
        let listed: Vec<Value> = get(&served, &served.viewer, "").await.json().await.unwrap();
        let worker = listed
            .iter()
            .find(|charge| charge["scope"] == "station:worker")
            .unwrap_or_else(|| panic!("the Station's missing charge is listed: {listed:?}"));
        assert_eq!(worker["missing"], true, "{worker}");
        assert_eq!(worker["configured"], false, "{worker}");
        assert!(
            worker["why"].as_str().unwrap().contains("station:worker"),
            "{worker}"
        );
        assert!(worker.get("from_template").is_none(), "{worker}");
        assert!(
            listed.iter().all(|charge| charge["scope"] != "station:hq"),
            "a charge the person may not see is not listed: {listed:?}"
        );
    }

    #[tokio::test]
    async fn a_station_kept_by_the_template_says_so() {
        let (served, _directory) = served_roster(&["m", "station:*"]).await;
        let listed: Vec<Value> = get(&served, &served.viewer, "").await.json().await.unwrap();
        let worker = listed
            .iter()
            .find(|charge| charge["scope"] == "station:worker")
            .unwrap_or_else(|| panic!("the template-kept Station is listed: {listed:?}"));
        assert_eq!(worker["from_template"], true, "{worker}");
        assert_eq!(worker["agent"], "007", "{worker}");
        assert!(worker.get("missing").is_none(), "{worker}");
    }

    /// The wake of `scope` the list shows for `id`.
    async fn wake_listed(served: &Served, scope: &str, id: &str) -> Value {
        let listed: Vec<Value> = get(served, &served.operator, "")
            .await
            .json()
            .await
            .unwrap();
        let charge = listed.iter().find(|c| c["scope"] == scope).unwrap();
        charge["wakes"]
            .as_array()
            .and_then(|wakes| wakes.iter().find(|wake| wake["id"] == id))
            .cloned()
            .unwrap_or(Value::Null)
    }

    #[test]
    fn no_record_means_no_station_holds_the_charge() {
        let limit = ai6::Limit::at(30);
        assert_eq!(
            blocked_by(None, Some("kg"), None, limit, 100.0),
            Some(WakeBlocked::NoStation)
        );
    }

    #[tokio::test]
    async fn a_wake_nobody_can_take_says_why() {
        let served = served_charges().await;
        let now = unix_timestamp().ok().unwrap();
        let wake: Value = post_wake(&served, &served.operator, "operation:G")
            .await
            .json()
            .await
            .unwrap();
        let id = wake["control"].as_str().unwrap().to_owned();
        // Nothing stops the Station that holds it.
        assert!(wake.get("blocked").is_none(), "{wake}");
        let listed = wake_listed(&served, "operation:G", &id).await;
        assert_eq!(listed["stage"], "waiting", "{listed}");
        assert!(listed.get("blocked").is_none(), "{listed}");

        let record = served.registry.charge("operation:G").unwrap().unwrap();
        let write = |update: ChargeUpdate, renew: Option<Duration>| {
            served
                .registry
                .update_charge("operation:G", "worker", record.fence, renew, update)
                .unwrap();
        };
        // The hour's turns are used: the next may start when the oldest leaves the hour.
        for index in 0..30 {
            let mut update = ChargeUpdate::default();
            update.turn_at = Some(now - 600.0 + f64::from(index));
            write(update, None);
        }
        let listed = wake_listed(&served, "operation:G", &id).await;
        assert_eq!(listed["blocked"]["reason"], "turns_used", "{listed}");
        assert_eq!(listed["blocked"]["used"], 30, "{listed}");
        assert_eq!(listed["blocked"]["limit"], 30, "{listed}");
        let next = listed["blocked"]["next_at"].as_f64().unwrap();
        assert!((next - (now - 600.0 + 3_600.0)).abs() < 1.0, "{listed}");
        let again: Value = post_wake(&served, &served.operator, "operation:G")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(again["state"], "pending", "{again}");
        assert_eq!(again["blocked"]["reason"], "turns_used", "{again}");

        // Its Agent cannot start: the first true reason wins over the hour's turns.
        write(
            ChargeUpdate::default()
                .turn_ended(true)
                .turn_failure(ChargeFailing::new("no key for the model").retry_after(now + 900.0)),
            None,
        );
        let listed = wake_listed(&served, "operation:G", &id).await;
        assert_eq!(
            listed["blocked"]["reason"], "agent_cannot_start",
            "{listed}"
        );
        assert_eq!(listed["blocked"]["why"], "no key for the model", "{listed}");
        assert_eq!(listed["blocked"]["agent"], "kg", "{listed}");

        // Its lease lapsed: nothing is running it, whatever else is so.
        write(ChargeUpdate::default(), Some(Duration::from_millis(1)));
        tokio::time::sleep(Duration::from_millis(20)).await;
        let listed = wake_listed(&served, "operation:G", &id).await;
        assert_eq!(listed["blocked"]["reason"], "lease_lapsed", "{listed}");
        assert_eq!(listed["blocked"]["station"], "worker", "{listed}");
    }

    #[tokio::test]
    async fn a_wake_names_the_turn_it_started() {
        let served = served_charges().await;
        let wake: Value = post_wake(&served, &served.operator, "operation:G")
            .await
            .json()
            .await
            .unwrap();
        let id = wake["control"].as_str().unwrap().to_owned();
        let record = served.registry.charge("operation:G").unwrap().unwrap();
        served
            .registry
            .update_charge(
                "operation:G",
                "worker",
                record.fence,
                None,
                ChargeUpdate::default().started(2_000.0, vec![id.clone()]),
            )
            .unwrap();
        let listed = wake_listed(&served, "operation:G", &id).await;
        assert_eq!(listed["stage"], "started", "{listed}");
        assert_eq!(listed["taken_by"], "worker", "{listed}");
        assert_eq!(listed["taken_at"], 2_000.0, "{listed}");
        assert_eq!(listed["turn_at"], 2_000.0, "{listed}");
        assert!(listed.get("blocked").is_none(), "{listed}");
        // The Station ends the turn: the wake is kept with the Run it took.
        served
            .registry
            .update_charge(
                "operation:G",
                "worker",
                record.fence,
                None,
                ChargeUpdate::default()
                    .run("claude", "run-7")
                    .took_controls(vec![id.clone()]),
            )
            .unwrap();
        let listed = wake_listed(&served, "operation:G", &id).await;
        assert_eq!(listed["stage"], "started", "{listed}");
        assert_eq!(listed["run"], "run-7", "{listed}");
    }
}
