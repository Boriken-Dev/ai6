//! The summary of what needs a person or is worth a look, for the signed-in person, read once and said the same way to
//! the Overview page and to Moneypenny.
//!
//! Every list in it is read through the routes the app already uses, with the person's own
//! token, so each read is authorized and audited as that route does it, compartment crossings
//! included. Nothing is kept: the summary is derived on each request.
//!
//! Each item says whether its condition is `current`, `historical` (it happened and has since
//! passed) or `unverified` (it was seen, and the check that would say whether it still holds
//! could not be made). A source that could not be read is named in `coverage`; the summary
//! never says everything is clear while one is missing.

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use ai6::wire::Attention;
use ai6::wire::assistant_events::RouteView;

use crate::moneypenny::routes::{Field, Limits, Page, Route};
use crate::naming::Waits;
use crate::{
    ApiError, BoardMission, BoardStation, Gateway, MissionsQuery, StationBoard, UserAuditQuery,
    bearer, green_ink, held, resolve_user, unix_timestamp,
};
use crate::{charges, pools, reports};

/// The audit action of a Station refusing a configuration.
const REFUSED_ACTION: &str = "config.refused";

/// `GET /v1/user/attention` filters.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AttentionQuery {
    /// Only this Operation, and the Stations that host it.
    operation_id: Option<String>,
}

/// What a condition's state is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Condition {
    /// It holds now, as of the check.
    Current,
    /// It happened and has since passed.
    Historical,
    /// It was seen, and whether it still holds could not be checked.
    Unverified,
}

/// The thing an item is about, with the route that opens it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entity {
    /// `run`, `mission`, `station`, `approval`, `brief`, `proposal`, `report`, `charge`,
    /// `account`, `revocation` or `assistant_proposal`.
    kind: Cow<'static, str>,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    station_id: Option<String>,
}

/// One thing that needs the person, or did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Item {
    /// Stable for the same condition, so a page can keep its place.
    id: String,
    /// `blocked_run`, `check_waits` (a Run that ended and that only a person can check), `green_ink`, `held_brief`, `mission_proposal`, `station_dark`,
    /// `config_refused`, `report`, `charge_failed`, `charge_lapsed`, `charge_missing`, `login_needs_person`,
    /// `environment_unreviewed` (a stored record whose variables hold Runs back),
    /// `destination_unreviewed` (one that sends credentials where nobody with the right to the secrets has said),
    /// `revocation_unread` (a revocation the gateway cannot read, which stops every use of a sealed secret) or
    /// `assistant_proposal`: a proposal from an assistant outside AI6 that waits for the person's
    /// Confirm (`GET /v1/user/assistant/proposals`).
    kind: Cow<'static, str>,
    /// Whether it waits for a person or is worth a look: one rule for every kind (`attention_of`).
    /// A reader that meets a word it does not know takes it as `worth_a_look`.
    #[serde(default)]
    attention: Attention,
    condition: Condition,
    /// One line, with identifiers; untrusted text in it is stripped of control characters.
    title: String,
    /// Why the condition is what it is, when there is more to say.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    entity: Entity,
    /// The app page that deals with it: `{"page": ..., ...}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<RouteView>,
    /// The same page as `app:/<page>?...`, for a link in text.
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<String>,
    /// What was checked for this item: `operation:G` or `station:NAME`.
    scope: String,
    /// When the gateway read its source, as Unix seconds.
    checked_at: f64,
    /// When the Station reported what the item rests on, when it is a Station fact.
    #[serde(skip_serializing_if = "Option::is_none")]
    observed_at: Option<f64>,
    /// When the condition began, as Unix seconds, when the data says.
    #[serde(skip_serializing_if = "Option::is_none")]
    since: Option<f64>,
    /// The configuration revision a refusal names.
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    /// Where a change to what the Station refused is reviewed and saved: the record editor on
    /// that Station's own records.
    #[serde(skip_serializing_if = "Option::is_none")]
    editor: Option<RouteView>,
    /// The same page as a link in text.
    #[serde(skip_serializing_if = "Option::is_none")]
    editor_link: Option<String>,
}

impl Item {
    /// Whether its condition holds now, or could not be checked.
    pub(crate) fn is_waiting(&self) -> bool {
        self.condition != Condition::Historical
    }

    /// Marks the item as a Station's refusal of `reason`, with the editor for its records.
    fn refusal(mut self, reason: &str, station: &str) -> Self {
        self.revision = revision_of(reason).map(str::to_owned);
        let (editor, editor_link) = page_at(
            Page::Stations,
            vec![
                ("station_id", Field::Text(station.to_owned())),
                ("section", Field::Text("configuration".to_owned())),
            ],
        );
        self.editor = editor;
        self.editor_link = editor_link;
        self
    }
}

/// How one source was read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Coverage {
    source: Cow<'static, str>,
    /// What the person calls it.
    label: Cow<'static, str>,
    /// `checked`, `partial`, `not_permitted` or `unavailable`.
    status: Cow<'static, str>,
    /// The scopes read: `operation:G`, `station:NAME` or `all`.
    checked: Vec<String>,
    /// Scopes the person may not read this from; not a gap, since it is theirs to see or not.
    not_permitted: Vec<String>,
    /// Scopes that could not be read now: a gap.
    unavailable: Vec<String>,
    /// Why the first scope in `unavailable` could not be read, in a few words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cause: Option<String>,
    checked_at: f64,
}

impl Coverage {
    fn new(source: &'static str, label: &'static str, now: f64) -> Self {
        Self {
            source: source.into(),
            label: label.into(),
            checked_at: now,
            ..Self::default()
        }
    }

    /// Notes that `scope` could not be read because of `cause`: kept short, and logged whole.
    fn gap(&mut self, scope: String, cause: &str, bytes: ai6::Limit) {
        tracing::warn!(
            source = %self.source,
            %scope,
            %cause,
            "an attention source could not be read"
        );
        if self.cause.is_none() {
            self.cause = Some(ai6::bounds::one_line_cut(cause, bytes));
        }
        self.unavailable.push(scope);
    }

    /// How the Missions queued through an assistant were read: `read` were looked at, `left` were not, being
    /// past `[timeline] attention_reads`, and the briefs of `failed` could not be read.
    pub(crate) fn queued_reads(now: f64, read: usize, left: usize, failed: usize) -> Self {
        let mut coverage = Self::new(
            "queued_missions",
            "Missions queued through an assistant",
            now,
        );
        if left == 0 && failed == 0 {
            coverage.checked.push("all".to_owned());
        } else if read > failed {
            coverage.checked.push("newest".to_owned());
        }
        if left > 0 {
            coverage
                .unavailable
                .push(format!("{left} Mission(s) past the reads bound"));
        }
        if failed > 0 {
            coverage
                .unavailable
                .push(format!("{failed} brief(s) that could not be read"));
        }
        coverage.settle()
    }

    fn settle(mut self) -> Self {
        self.status = match (
            self.checked.is_empty(),
            self.not_permitted.is_empty() && self.unavailable.is_empty(),
        ) {
            (_, true) => "checked",
            (false, false) => "partial",
            (true, false) if self.unavailable.is_empty() => "not_permitted",
            (true, false) => "unavailable",
        }
        .into();
        self
    }
}

/// A source with a gap, as the headline names it: its scopes, when not the whole, and why.
fn gap_label(read: &Coverage) -> String {
    let mut label = read.label.to_string();
    if !read.unavailable.iter().all(|scope| scope == "all") {
        label = format!("{label} ({})", read.unavailable.join(", "));
    }
    match &read.cause {
        Some(cause) => format!("{label}: {cause}"),
        None => label,
    }
}

/// How a read ended.
enum Read<T> {
    Done(T),
    NotPermitted,
    /// The read failed; the text is the error's message.
    Unavailable(String),
}

impl<T> Read<T> {
    fn of(result: Result<T, ApiError>) -> Self {
        match result {
            Ok(value) => Self::Done(value),
            Err(error) if error.status == StatusCode::FORBIDDEN => Self::NotPermitted,
            Err(error) => Self::Unavailable(error.message.into_owned()),
        }
    }
}

/// Which Operations and Stations a summary covers.
#[derive(Debug, Serialize, Deserialize)]
struct Scope {
    /// `all` (every Operation the person may read) or `operation`.
    kind: Cow<'static, str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_id: Option<String>,
    /// The Operations read, as the person may read them.
    operations: Vec<String>,
    /// The Stations read.
    stations: Vec<String>,
    /// In words: "All accessible Operations" or "Operation G".
    label: String,
}

/// The whole answer.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Summary {
    /// When the gateway made the checks, as Unix seconds.
    checked_at: f64,
    scope: Scope,
    /// Current and unverified items first, historical last, each newest first.
    items: Vec<Item>,
    /// Items found past the configured count, left out.
    omitted: usize,
    coverage: Vec<Coverage>,
    /// Whether every source was read: only then is "nothing needs a person or a look" a fact.
    complete: bool,
    /// Whether nothing is current or unverified and the checks were complete.
    clear: bool,
    /// Current items.
    current: usize,
    /// Items seen whose present state could not be checked.
    unverified: usize,
    /// Conditions that have passed.
    historical: usize,
    /// The answer in a sentence, saying what was and was not checked.
    headline: String,
}

/// What the `config_refusals` tool tells her of a summary.
#[derive(Debug, Serialize)]
pub(crate) struct Refusals {
    checked_at: f64,
    refusals: Vec<Item>,
    /// Whether the Stations and the audit were read in full.
    complete: bool,
    coverage: Vec<Coverage>,
}

/// What a digest takes of a summary: the items it keeps and how well they were read.
#[derive(Debug)]
pub(crate) struct Kept {
    /// The items kept, as the summary ordered them.
    pub(crate) items: Vec<Item>,
    /// Items found past the configured count, left out.
    pub(crate) omitted: usize,
    /// How each source was read.
    pub(crate) coverage: Vec<Coverage>,
    /// Whether every source was read.
    pub(crate) complete: bool,
    /// Whether nothing is current or unverified and the checks were complete.
    pub(crate) clear: bool,
}

impl Summary {
    /// What waits for the person (current or unverified), and, with `since`, the conditions that
    /// began at or after it and have passed. Nothing is read again: it is the summary as made.
    pub(crate) fn keep(self, since: Option<f64>) -> Kept {
        let items = self
            .items
            .into_iter()
            .filter(|item| {
                item.condition != Condition::Historical
                    || since.is_some_and(|since| item.since.is_some_and(|began| began >= since))
            })
            .collect();
        Kept {
            items,
            omitted: self.omitted,
            coverage: self.coverage,
            complete: self.complete,
            clear: self.clear,
        }
    }

    /// The configuration refusals of the summary, of `station` alone when it is named, with how
    /// the Stations and the audit were read.
    pub(crate) fn refusals(self, station: Option<&str>) -> Refusals {
        let refusals = self
            .items
            .into_iter()
            .filter(|item| item.kind == "config_refused")
            .filter(|item| {
                station.is_none_or(|station| item.entity.station_id.as_deref() == Some(station))
            })
            .collect();
        let coverage: Vec<Coverage> = self
            .coverage
            .into_iter()
            .filter(|read| matches!(read.source.as_ref(), "stations" | "audit"))
            .collect();
        Refusals {
            checked_at: self.checked_at,
            refusals,
            complete: coverage.iter().all(|read| read.unavailable.is_empty()),
            coverage,
        }
    }
}

/// The summary of everything the caller may read, read with the caller's own credential: the
/// answer of `GET /v1/user/attention`.
pub(crate) async fn summary(gateway: &Gateway, headers: &HeaderMap) -> Result<Summary, ApiError> {
    read(
        State(gateway.clone()),
        headers.clone(),
        Query(AttentionQuery::default()),
    )
    .await
    .map(|Json(summary)| summary)
}

/// `GET /v1/user/attention`.
pub(crate) async fn read(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<AttentionQuery>,
) -> Result<Json<Summary>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let wanted = query
        .operation_id
        .map(|operation| {
            ai6_diptel::OperationId::new(operation)
                .map(|operation| operation.to_string())
                .map_err(|_| ApiError::bad_request())
        })
        .transpose()?;
    let now = unix_timestamp()?;
    let limits = gateway.config.unex().timeline.clone();
    let cause_bytes = gateway.config.unex().text.attention_cause_bytes;

    let mut coverage = Vec::new();
    let mut found: Vec<Item> = Vec::new();

    // Stations, and with them which Operations the person may read.
    let mut stations_read = Coverage::new("stations", "Stations", now);
    let board = match Read::of(
        crate::stations(State(gateway.clone()), headers.clone())
            .await
            .map(|Json(board)| board),
    ) {
        Read::Done(board) => {
            stations_read.checked.push("all".to_owned());
            board
        }
        Read::NotPermitted => {
            stations_read.not_permitted.push("all".to_owned());
            empty_board()
        }
        Read::Unavailable(cause) => {
            stations_read.gap("all".to_owned(), &cause, cause_bytes);
            empty_board()
        }
    };
    let names = names_of(&board);
    let stations: Vec<&BoardStation> = board
        .stations
        .iter()
        .filter(|station| {
            wanted
                .as_ref()
                .is_none_or(|operation| station.operations.contains(operation))
        })
        .collect();

    // What stops the whole site, as the gateway's own trust reads it. Every gateway names the
    // record by the same item, so a site has one however many say it.
    for degradation in &board.gateway_degraded {
        if degradation.kind != crate::board::REVOCATION {
            continue;
        }
        let name = plain(&degradation.subject);
        found.push(item(
            format!("revocation_unread:{name}"),
            "revocation_unread",
            Condition::Current,
            "A revocation cannot be read, so no sealed secret is used until it reads".to_owned(),
            Some(plain(&degradation.reason)),
            Entity {
                kind: "revocation".into(),
                id: name,
                operation_id: None,
                station_id: None,
            },
            target(Page::Stations, &[]),
            "gateway",
            now,
            None,
            None,
        ));
    }

    // Runs: the Mission list, which also names each Mission.
    let mut runs_read = Coverage::new("runs", "Runs", now);
    let missions: Vec<BoardMission> = match Read::of(
        crate::missions(
            State(gateway.clone()),
            headers.clone(),
            Query(MissionsQuery {
                operation: wanted.clone(),
                ..MissionsQuery::default()
            }),
        )
        .await
        .map(|Json(missions)| missions),
    ) {
        Read::Done(missions) => {
            runs_read.checked.push(scope_of(wanted.as_deref()));
            missions
        }
        Read::NotPermitted => {
            runs_read.not_permitted.push(scope_of(wanted.as_deref()));
            Vec::new()
        }
        Read::Unavailable(cause) => {
            runs_read.gap(scope_of(wanted.as_deref()), &cause, cause_bytes);
            Vec::new()
        }
    };

    // The Operations to look in: those the person may read, or the one asked for.
    let mut operations = operations_of(&board, None);
    operations.extend(missions.iter().map(|mission| mission.operation_id.clone()));
    // A Mission or the tree's lineage may still name an Operation no Station lists any more;
    // reading it is refused as unknown every time, and the coverage would call that a gap that
    // never closes.
    if let Some(registry) = &gateway.registry {
        let listed = crate::registered_operations(registry).await?;
        operations.retain(|operation| listed.contains(operation));
    }
    if let Some(operation) = &wanted {
        operations.retain(|candidate| candidate == operation);
        if board.operations.is_empty() {
            operations.insert(operation.clone());
        }
    }

    // What waits for a decision, per Operation.
    let mut green_read = Coverage::new("green_ink", "Green ink requests", now);
    let mut held_read = Coverage::new("held_briefs", "Held briefs", now);
    let mut proposals_read = Coverage::new("mission_proposals", "Mission proposals", now);
    let mut pools_read = Coverage::new("pools", "Harness logins", now);
    let mut told_of: BTreeSet<String> = BTreeSet::new();
    let mut asked: BTreeSet<(String, String)> = BTreeSet::new();
    for operation in &operations {
        let scope = format!("operation:{operation}");
        let (requests, briefs, proposals, pools) = tokio::join!(
            green_ink::pending(
                State(gateway.clone()),
                headers.clone(),
                Path(operation.clone())
            ),
            held::summary(
                State(gateway.clone()),
                headers.clone(),
                Path(operation.clone())
            ),
            crate::list_user_mission_proposals(
                State(gateway.clone()),
                headers.clone(),
                Path(operation.clone())
            ),
            async {
                // A gateway that keeps no Registry holds no logins to ask after.
                gateway.registry.as_ref()?;
                Some(
                    pools::operation_pools(
                        State(gateway.clone()),
                        headers.clone(),
                        Path(operation.clone()),
                    )
                    .await,
                )
            },
        );
        match pools.map(Read::of) {
            None => {}
            Some(Read::Done(Json(board))) => {
                pools_read.checked.push(scope.clone());
                for account in board.accounts {
                    let Some(login) = account.login else {
                        continue;
                    };
                    let Some(why) = login.needs_person else {
                        continue;
                    };
                    let name = format!("{}/{}", account.pool, account.account);
                    // One account may serve several Operations: it is one item.
                    if !told_of.insert(name.clone()) {
                        continue;
                    }
                    found.push(item(
                        format!("login_needs_person:{name}"),
                        "login_needs_person",
                        Condition::Current,
                        format!(
                            "Account {} needs a person to sign it in again",
                            plain(&name)
                        ),
                        Some(format!(
                            "{} On a host where its CLI is signed in, run: {}",
                            plain(&why),
                            login
                                .needs_person_command
                                .as_deref()
                                .map(plain)
                                .unwrap_or_default()
                        )),
                        Entity {
                            kind: "account".into(),
                            id: name,
                            operation_id: Some(operation.clone()),
                            station_id: None,
                        },
                        target(
                            Page::Pools,
                            &[
                                ("operation_id", operation.as_str()),
                                ("pool", account.pool.as_str()),
                            ],
                        ),
                        &scope,
                        now,
                        None,
                        login.last_attempt_at,
                    ));
                }
            }
            Some(Read::NotPermitted) => pools_read.not_permitted.push(scope.clone()),
            Some(Read::Unavailable(cause)) => pools_read.gap(scope.clone(), &cause, cause_bytes),
        }
        match Read::of(requests) {
            Read::Done((_, Json(requests))) => {
                green_read.checked.push(scope.clone());
                let requests = requests.into_iter().map(|listed| listed.record).collect();
                push_green_ink(
                    requests, operation, &names, &scope, now, &mut asked, &mut found,
                );
            }
            Read::NotPermitted => {
                green_read.not_permitted.push(scope.clone());
                if let Read::Done((_, Json(questions))) = Read::of(
                    green_ink::questions(
                        State(gateway.clone()),
                        headers.clone(),
                        Path(operation.clone()),
                    )
                    .await,
                ) {
                    push_green_ink(
                        questions, operation, &names, &scope, now, &mut asked, &mut found,
                    );
                }
            }
            Read::Unavailable(cause) => green_read.gap(scope.clone(), &cause, cause_bytes),
        }
        match Read::of(briefs) {
            Read::Done(Json(briefs)) => {
                held_read.checked.push(scope.clone());
                for entry in briefs {
                    let entity = Entity {
                        kind: "brief".into(),
                        id: entry.key.clone(),
                        operation_id: Some(operation.clone()),
                        station_id: None,
                    };
                    found.push(item(
                        format!("held_brief:{operation}:{}", entry.key),
                        "held_brief",
                        Condition::Current,
                        match &entry.title {
                            Some(title) => format!(
                                "Brief \"{}\" is held for review in Operation {}",
                                plain(title),
                                called(&names, operation)
                            ),
                            None => format!(
                                "A brief is held for review in Operation {}",
                                called(&names, operation)
                            ),
                        },
                        None,
                        entity,
                        target(
                            Page::Briefings,
                            &[
                                ("tab", "held"),
                                ("operation_id", operation.as_str()),
                                ("item_id", entry.key.as_str()),
                            ],
                        ),
                        &scope,
                        now,
                        None,
                        Some(entry.held_at),
                    ));
                }
            }
            Read::NotPermitted => held_read.not_permitted.push(scope.clone()),
            Read::Unavailable(cause) => held_read.gap(scope.clone(), &cause, cause_bytes),
        }
        match Read::of(proposals) {
            Read::Done(Json(proposals)) => {
                proposals_read.checked.push(scope.clone());
                for proposal in proposals {
                    let entity = Entity {
                        kind: "proposal".into(),
                        id: proposal.id.clone(),
                        operation_id: Some(operation.clone()),
                        station_id: None,
                    };
                    found.push(item(
                        format!("mission_proposal:{operation}:{}", proposal.id),
                        "mission_proposal",
                        Condition::Current,
                        format!(
                            "Mission proposal \"{}\" waits for a decision in Operation {}",
                            plain(&proposal.brief.title),
                            called(&names, operation)
                        ),
                        None,
                        entity,
                        target(
                            Page::Briefings,
                            &[
                                ("tab", "proposals"),
                                ("operation_id", operation.as_str()),
                                ("item_id", proposal.id.as_str()),
                            ],
                        ),
                        &scope,
                        now,
                        None,
                        Some(proposal.created_at),
                    ));
                }
            }
            Read::NotPermitted => proposals_read.not_permitted.push(scope.clone()),
            Read::Unavailable(cause) => proposals_read.gap(scope.clone(), &cause, cause_bytes),
        }
    }

    // A Run that ended and that no charge can check. One a charge will check waits for nobody yet.
    for mission in &missions {
        let Some(wait) = mission
            .wait
            .as_ref()
            .filter(|wait| wait.by == Some(ai6::RunChecker::Person))
        else {
            continue;
        };
        found.push(item(
            format!("check_waits:{}:{}", mission.operation_id, wait.run_id),
            "check_waits",
            Condition::Current,
            format!(
                "Mission {} ended and waits for you to check it",
                plain(&mission.handle)
            ),
            Some(plain(&wait.words)),
            Entity {
                kind: "mission".into(),
                id: mission.mission_id.clone(),
                operation_id: Some(mission.operation_id.clone()),
                station_id: None,
            },
            target(
                Page::Missions,
                &[
                    ("operation_id", mission.operation_id.as_str()),
                    ("mission_id", mission.mission_id.as_str()),
                    ("tab", "verification"),
                ],
            ),
            &format!("operation:{}", mission.operation_id),
            now,
            None,
            wait.since.map(|since| since as f64),
        ));
    }

    // Blocked Runs; one held for green ink is the request waiting for it, not a second item.
    for mission in &missions {
        for run in &mission.runs {
            if run.state.as_deref() != Some("blocked") {
                continue;
            }
            let green = run.reason.as_deref() == Some("green-ink");
            if green && asked.contains(&(mission.operation_id.clone(), run.run_id.clone())) {
                continue;
            }
            let handle = plain(&mission.handle);
            let title = if green {
                format!("Run {} of Mission {handle} waits for green ink", run.run_id)
            } else {
                format!(
                    "Run {} of Mission {handle} is blocked{}",
                    run.run_id,
                    run.reason
                        .as_deref()
                        .map(|reason| format!(": {}", plain(reason)))
                        .unwrap_or_default()
                )
            };
            let route = if green {
                target(
                    Page::GreenInk,
                    &[("operation_id", mission.operation_id.as_str())],
                )
            } else {
                target(
                    Page::Missions,
                    &[
                        ("operation_id", mission.operation_id.as_str()),
                        ("mission_id", mission.mission_id.as_str()),
                    ],
                )
            };
            let entity = Entity {
                kind: "run".into(),
                id: run.run_id.clone(),
                operation_id: Some(mission.operation_id.clone()),
                station_id: run.station_id.clone(),
            };
            let mut blocked = item(
                format!("blocked_run:{}:{}", mission.operation_id, run.run_id),
                "blocked_run",
                Condition::Current,
                title,
                None,
                entity,
                route,
                &format!("operation:{}", mission.operation_id),
                now,
                None,
                run.updated_at,
            );
            blocked.attention = run_attention(Some("blocked"), run.reason.as_deref())
                .unwrap_or(Attention::WorthALook);
            found.push(blocked);
        }
    }

    // Stations: dark ones, and the configuration each runs.
    let mut audit_read = Coverage::new("audit", "Configuration refusal history", now);
    for station in &stations {
        let scope = format!("station:{}", station.station_id);
        // This Station's audit log, which the person may or may not read.
        let refusals = match Read::of(
            crate::audit_listing(
                gateway.clone(),
                headers.clone(),
                UserAuditQuery {
                    operation_id: None,
                    station_id: Some(station.station_id.clone()),
                    action: Some(REFUSED_ACTION.to_owned()),
                    before: None,
                    limit: Some(limits.max_audit_page.or_max()),
                },
            )
            .await
            .map(|listing| listing.entries),
        ) {
            Read::Done(records) => {
                audit_read.checked.push(scope.clone());
                records
            }
            Read::NotPermitted => {
                audit_read.not_permitted.push(scope.clone());
                Vec::new()
            }
            Read::Unavailable(cause) => {
                audit_read.gap(scope.clone(), &cause, cause_bytes);
                Vec::new()
            }
        };
        let entity = Entity {
            kind: "station".into(),
            id: station.station_id.clone(),
            operation_id: None,
            station_id: Some(station.station_id.clone()),
        };
        let route = target(
            Page::Stations,
            &[("station_id", station.station_id.as_str())],
        );
        let observed = (station.seen > 0.0).then_some(station.seen);
        if !station.healthy {
            found.push(item(
                format!("station_dark:{}", station.station_id),
                "station_dark",
                Condition::Current,
                format!("Station {} has gone dark", station.station_id),
                None,
                entity.clone(),
                route.clone(),
                &scope,
                now,
                observed,
                observed,
            ));
        }
        let config = station.config.as_ref();
        let current: Vec<&String> = config
            .map(|config| config.refused.iter().collect())
            .unwrap_or_default();
        let running = config.and_then(|config| config.revision.clone());
        let settings = target(
            Page::Stations,
            &[
                ("station_id", station.station_id.as_str()),
                ("tab", "settings"),
            ],
        );
        let mut seen_now: BTreeSet<String> = BTreeSet::new();
        // A Station that is dark reported these when it last could; whether they still hold is
        // not known.
        let condition = if station.healthy {
            Condition::Current
        } else {
            Condition::Unverified
        };
        for reason in &current {
            let key = refusal_key(reason);
            seen_now.insert(key.clone());
            found.push(
                item(
                    format!("config_refused:{}:{key}", station.station_id),
                    "config_refused",
                    condition,
                    format!(
                        "Station {} refused a configuration{} and keeps running {}",
                        station.station_id,
                        revision_of(reason)
                            .map(|revision| format!(" (revision {revision})"))
                            .unwrap_or_default(),
                        running
                            .as_deref()
                            .map(|revision| format!("revision {revision}"))
                            .unwrap_or_else(|| "the last good one".to_owned())
                    ),
                    Some(plain(reason)),
                    entity.clone(),
                    settings.clone(),
                    &scope,
                    now,
                    observed,
                    None,
                )
                .refusal(reason, &station.station_id),
            );
        }
        // Past refusals, from the audit log, against what the Station reports now.
        let mut shown: BTreeSet<String> = BTreeSet::new();
        for record in refusals.iter().map(|entry| &entry.record).filter(|record| {
            record.action == REFUSED_ACTION
                && record.resource.as_deref() == Some(scope.as_str())
                && limits
                    .attention_history
                    .allows_secs((now - record.at).max(0.0))
        }) {
            let key = refusal_key(&record.target);
            if seen_now.contains(&key) || !shown.insert(key.clone()) {
                continue;
            }
            let (condition, detail) = history_of(station, config.is_some(), running.as_deref());
            found.push(
                item(
                    format!("config_refused:{}:{key}", station.station_id),
                    "config_refused",
                    condition,
                    format!(
                        "Station {} refused a configuration{}",
                        station.station_id,
                        revision_of(&record.target)
                            .map(|revision| format!(" (revision {revision})"))
                            .unwrap_or_default()
                    ),
                    Some(format!("{} {}", plain(&record.target), detail)),
                    entity.clone(),
                    settings.clone(),
                    &scope,
                    now,
                    observed,
                    Some(record.at),
                )
                .refusal(&record.target, &station.station_id),
            );
        }
    }

    // Reports waiting for an assessment, and charges that failed or lapsed. A gateway that keeps
    // no Registry holds neither, so neither is read.
    let mut reports_read = Coverage::new("reports", "Unassessed Reports", now);
    let mut charges_read = Coverage::new("charges", "Charges", now);
    if gateway.registry.is_some() {
        let scopes = report_scopes(&operations, stations.iter().copied(), wanted.is_some());
        let open = reports::open_reports(
            &gateway,
            &headers,
            &scopes,
            // Every open Report is counted, so the totals say how many there are; only the
            // items kept are cut at `attention_items`.
            usize::MAX,
        )
        .await;
        reports_read.checked = open.checked;
        reports_read.unavailable = open.unavailable;
        reports_read.cause = open.cause;
        // M's Reports are for the few who hold `config:reports`; the rest are not told.
        reports_read.not_permitted = open
            .not_permitted
            .into_iter()
            .filter(|scope| scope != "m")
            .collect();
        for report in open.reports {
            let (label, operation_id, station_id) = match report.scope.split_once(':') {
                Some(("operation", id)) => (
                    format!("Operation {}", called(&names, id)),
                    Some(id.to_owned()),
                    None,
                ),
                Some(("station", id)) => (format!("Station {id}"), None, Some(id.to_owned())),
                _ => ("M".to_owned(), None, None),
            };
            let kind = report
                .kind
                .as_deref()
                .map(|kind| format!(" ({})", plain(kind)))
                .unwrap_or_default();
            let (title, detail) = match &report.title {
                Some(title) => (
                    format!(
                        "Report \"{}\"{kind} waits for an assessment in {label}",
                        plain(title)
                    ),
                    report.severity.as_deref().map(|severity| {
                        format!(
                            "Severity {}{}.",
                            plain(severity),
                            report
                                .priority
                                .as_deref()
                                .map(|priority| format!(", priority {}", plain(priority)))
                                .unwrap_or_default()
                        )
                    }),
                ),
                None => (format!("A Report waits for an assessment in {label}"), None),
            };
            found.push(item(
                format!("report:{}", report.id),
                "report",
                Condition::Current,
                title,
                detail,
                Entity {
                    kind: "report".into(),
                    id: report.id.clone(),
                    operation_id,
                    station_id,
                },
                target(Page::Reports, &[("report_id", report.id.as_str())]),
                &report.scope,
                now,
                None,
                report.created,
            ));
        }

        match Read::of(
            charges::list(State(gateway.clone()), headers.clone())
                .await
                .map(|Json(charges)| charges),
        ) {
            Read::Done(charges) => {
                charges_read.checked.push("all".to_owned());
                for charge in charges {
                    for trouble in charge.trouble() {
                        let (operation_id, station_id) = match charge.scope().split_once(':') {
                            Some(("operation", id)) => (Some(id.to_owned()), None),
                            Some(("station", id)) => (None, Some(id.to_owned())),
                            _ => (None, None),
                        };
                        let route = match (&operation_id, &station_id) {
                            (Some(operation), _) => {
                                target(Page::Charges, &[("operation_id", operation.as_str())])
                            }
                            (_, Some(station)) => {
                                target(Page::Charges, &[("station_id", station.as_str())])
                            }
                            _ => target(Page::Charges, &[("charge", "m")]),
                        };
                        found.push(item(
                            format!("{}:{}", trouble.kind, charge.scope()),
                            trouble.kind,
                            Condition::Current,
                            format!("{} {}", charge.label(&names), trouble.title),
                            Some(trouble.detail),
                            Entity {
                                kind: "charge".into(),
                                id: charge.scope().to_owned(),
                                operation_id,
                                station_id,
                            },
                            route,
                            &format!("charge:{}", charge.scope()),
                            now,
                            None,
                            trouble.since,
                        ));
                    }
                }
            }
            Read::NotPermitted => charges_read.not_permitted.push("all".to_owned()),
            Read::Unavailable(cause) => charges_read.gap("all".to_owned(), &cause, cause_bytes),
        }
    }

    // What an assistant outside AI6 proposed waits for the person's own sign-in: a key is told
    // nothing of it, nor is a tool (Moneypenny's, or an outside assistant's, which runs under
    // the person's sign-in), and it belongs to no Operation.
    if ai6::key_id(&person).is_none()
        && !headers.contains_key(crate::moneypenny::tools::TOOL_CALL_HEADER)
        && wanted.is_none()
        && let Some(assistant) = gateway.assistant()
    {
        let mut proposed_read =
            Coverage::new("assistant_proposals", "Proposals from your assistant", now);
        match crate::moneypenny::proposals::waiting_for(&gateway, &assistant, &person, false).await
        {
            Ok(waiting) => {
                proposed_read.checked.push("all".to_owned());
                for proposal in waiting.into_iter().filter(|proposal| {
                    proposal.status
                        == ai6::wire::assistant_proposals::AssistantProposalStatus::Pending
                }) {
                    found.push(item(
                        format!("assistant_proposal:{}", proposal.id),
                        "assistant_proposal",
                        Condition::Current,
                        format!(
                            "An assistant outside AI6 proposes: {}",
                            // One line the person reads, as long as a commit's subject.
                            crate::moneypenny::tools::cut_chars(
                                &plain(&proposal.card.summary),
                                crate::moneypenny::gateway_limits(&gateway).change_message_chars,
                            )
                        ),
                        None,
                        Entity {
                            kind: "assistant_proposal".into(),
                            id: proposal.id.clone(),
                            operation_id: None,
                            station_id: None,
                        },
                        target(Page::Tasks, &[]),
                        "person",
                        now,
                        None,
                        Some(proposal.created_at),
                    ));
                }
            }
            Err(_) => proposed_read.unavailable.push("all".to_owned()),
        }
        coverage.push(proposed_read.settle());
    }

    // A Run whose Agent asked for a secret waits on a person to give it. A gateway that keeps no
    // Registry holds no prompts to ask after.
    let mut prompts_read = Coverage::new("secret_prompts", "Secret prompts", now);
    if gateway.registry.is_some() {
        match Read::of(
            crate::secret_prompts::wanted(State(gateway.clone()), headers.clone())
                .await
                .map(|Json(runs)| runs),
        ) {
            Read::Done(runs) => {
                prompts_read.checked.push("all".to_owned());
                for run in runs
                    .into_iter()
                    .filter(|run| wanted.as_deref().is_none_or(|only| run.operation == only))
                {
                    found.push(item(
                        format!("secret_prompt:{}:{}", run.operation, run.run_id),
                        "secret_prompt",
                        Condition::Current,
                        format!(
                            "Run {} in Operation {} asks for a secret",
                            plain(&run.run_id),
                            called(&names, &run.operation)
                        ),
                        None,
                        Entity {
                            kind: "run".into(),
                            id: run.run_id.clone(),
                            operation_id: Some(run.operation.clone()),
                            station_id: None,
                        },
                        target(
                            Page::Runs,
                            &[
                                ("operation_id", run.operation.as_str()),
                                ("run_id", run.run_id.as_str()),
                            ],
                        ),
                        &format!("operation:{}", run.operation),
                        now,
                        None,
                        Some(run.at),
                    ));
                }
            }
            Read::NotPermitted => prompts_read.not_permitted.push("all".to_owned()),
            Read::Unavailable(cause) => prompts_read.gap("all".to_owned(), &cause, cause_bytes),
        }
        coverage.push(prompts_read.settle());
    }

    // A record that says where credentials go waits for a person with the right to the secrets to save it, and some hold
    // Runs back until then. The records are the configuration's, so a summary of one Operation leaves them out.
    let mut held_records = Coverage::new("environment", "Agents' and loadouts' environment", now);
    if wanted.is_none() && gateway.roster.is_some() {
        match Read::of(crate::naming::unsaved(&gateway, &person).await) {
            Read::Done(unsaved) => {
                let undescribed: usize = unsaved
                    .records
                    .iter()
                    .map(|held| held.undescribed.len())
                    .sum();
                if !unsaved.described {
                    held_records.checked.push("the rest".to_owned());
                    held_records.gap(
                        "Operations' Sources".to_owned(),
                        "what the Stations' providers say of their settings could not be read",
                        cause_bytes,
                    );
                } else if undescribed > 0 {
                    held_records.checked.push("the rest".to_owned());
                    held_records.unavailable.push(format!(
                        "{undescribed} Source(s) whose provider no Station describes"
                    ));
                } else {
                    held_records.checked.push("all".to_owned());
                }
                for held in unsaved.records {
                    let name = held.record.name();
                    let place = match &held.scope {
                        ai6::ConfigScope::Global => String::new(),
                        own => format!(" of {}", own.as_text()),
                    };
                    let (page, what) = match held.record {
                        ai6::ConfigRecord::Agent => (Page::Agents, "Agent"),
                        ai6::ConfigRecord::Operation => (Page::Operations, "Operation"),
                        ai6::ConfigRecord::Overlay => (Page::Overlays, "Overlay"),
                        ai6::ConfigRecord::Theater => (Page::Theaters, "Theater"),
                        _ => (Page::Loadouts, "Loadout"),
                    };
                    let places = held
                        .places
                        .iter()
                        .map(|place| plain(place))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let (kind, waits, sent) = match held.waits {
                        Waits::Runs => (
                            "environment_unreviewed",
                            "holds back Runs",
                            "a Run sends its harness's login or another loadout's secrets",
                        ),
                        Waits::Reviews => (
                            "environment_unreviewed",
                            "holds back the reviews done with it",
                            "a review sends its harness's login",
                        ),
                        Waits::Nothing => (
                            "destination_unreviewed",
                            "waits for a person's approval",
                            "credentials are sent",
                        ),
                    };
                    let entity = || Entity {
                        kind: name.into(),
                        id: held.key.clone(),
                        operation_id: None,
                        station_id: None,
                    };
                    for source in &held.undescribed {
                        found.push(item(
                            format!("source_undescribed:{name}:{}:{}:{source}", held.scope.as_text(), held.key),
                            "source_undescribed",
                            Condition::Current,
                            format!("{what} {}{place} has a Source nobody can check", plain(&held.key)),
                            Some(format!(
                                "{}: its provider is not described by any Station, so whether it names a secret, and where that is sent, is not known. A Station that has the provider says it; or take the Source out",
                                plain(source)
                            )),
                            entity(),
                            target(page, &[]),
                            "configuration",
                            now,
                            None,
                            None,
                        ));
                    }
                    if held.places.is_empty() {
                        continue;
                    }
                    found.push(item(
                        format!("{kind}:{name}:{}:{}", held.scope.as_text(), held.key),
                        kind,
                        Condition::Current,
                        format!(
                            "{what} {}{place} {waits}",
                            plain(&held.key)
                        ),
                        Some(format!(
                            "{places} may say where {sent}, and nobody with config.manage on config:secret has saved it: such a person saves the record as it is, or takes it out{}",
                            if held.waits == Waits::Nothing { ". Its Runs go on meanwhile" } else { "" }
                        )),
                        entity(),
                        target(page, &[]),
                        "configuration",
                        now,
                        None,
                        None,
                    ));
                }
            }
            Read::NotPermitted => held_records.not_permitted.push("all".to_owned()),
            Read::Unavailable(cause) => held_records.gap("all".to_owned(), &cause, cause_bytes),
        }
        coverage.push(held_records.settle());
    }

    for read in [
        stations_read,
        runs_read,
        green_read,
        held_read,
        proposals_read,
        audit_read,
        reports_read,
        charges_read,
        pools_read,
    ] {
        coverage.push(read.settle());
    }

    found.sort_by(|left, right| {
        rank(left.condition)
            .cmp(&rank(right.condition))
            // What stops the whole site is never the item a long list cuts.
            .then((left.kind != "revocation_unread").cmp(&(right.kind != "revocation_unread")))
            .then(
                right
                    .since
                    .unwrap_or(0.0)
                    .total_cmp(&left.since.unwrap_or(0.0)),
            )
            .then(left.id.cmp(&right.id))
    });
    let counts = |condition| {
        found
            .iter()
            .filter(|item| item.condition == condition)
            .count()
    };
    let (current, unverified, historical) = (
        counts(Condition::Current),
        counts(Condition::Unverified),
        counts(Condition::Historical),
    );
    let needs = found
        .iter()
        .filter(|item| {
            item.condition == Condition::Current && item.attention == Attention::NeedsPerson
        })
        .count();
    let mut omitted = 0;
    if !limits.attention_items.allows(found.len()) {
        let keep = limits.attention_items.or_max();
        omitted = found.len() - keep;
        found.truncate(keep);
    }
    let scope = Scope {
        kind: if wanted.is_some() { "operation" } else { "all" }.into(),
        label: wanted.as_ref().map_or_else(
            || "All accessible Operations".to_owned(),
            |operation| format!("Operation {}", called(&names, operation)),
        ),
        operation_id: wanted,
        operations: operations.into_iter().collect(),
        stations: stations
            .iter()
            .map(|station| station.station_id.clone())
            .collect(),
    };
    let gaps: Vec<String> = coverage
        .iter()
        .filter(|read| !read.unavailable.is_empty())
        .map(gap_label)
        .collect();
    let complete = gaps.is_empty();
    let clear = complete && current == 0 && unverified == 0;
    let headline = headline(
        &scope.label,
        Counts {
            needs,
            current,
            unverified,
            historical,
            omitted,
        },
        &gaps,
        &coverage,
    );
    Ok(Json(Summary {
        checked_at: now,
        scope,
        items: found,
        omitted,
        coverage,
        complete,
        clear,
        current,
        unverified,
        historical,
        headline,
    }))
}

fn empty_board() -> StationBoard {
    StationBoard {
        stations: Vec::new(),
        headquarters_station: None,
        gateway_degraded: Vec::new(),
        gateway_settings: None,
        operations: Vec::new(),
    }
}

fn scope_of(operation: Option<&str>) -> String {
    operation.map_or_else(
        || "all".to_owned(),
        |operation| format!("operation:{operation}"),
    )
}

/// What an item of `kind` is for the person. What waits on a person alone, whatever the Agent
/// or a charge could do by default, is `needs_person`: a green-ink request or question, a Run
/// that asks for a secret, a brief or a proposal held for a decision, an account whose login
/// needs somebody. Everything else is a fault or a change worth a look.
pub(crate) fn attention_of(kind: &str) -> Attention {
    match kind {
        "green_ink"
        | "check_waits"
        | "secret_prompt"
        | "held_brief"
        | "mission_proposal"
        | "assistant_proposal"
        | "login_needs_person"
        | "environment_unreviewed"
        | "destination_unreviewed"
        | "revocation_unread" => Attention::NeedsPerson,
        _ => Attention::WorthALook,
    }
}

/// What a Run is for the person, by its state and reason: `needs_person` while it is blocked on
/// green ink or a question, or a verification waits for a decision; `worth_a_look` when it is
/// blocked for another reason, stalled, failed, quarantined or held; nothing otherwise.
pub(crate) fn run_attention(state: Option<&str>, reason: Option<&str>) -> Option<Attention> {
    match (state?, reason) {
        ("blocked", Some("green-ink")) | ("verifying", _) => Some(Attention::NeedsPerson),
        ("blocked" | "stalled" | "failed" | "quarantined" | "held", _) => {
            Some(Attention::WorthALook)
        }
        _ => None,
    }
}

fn rank(condition: Condition) -> u8 {
    match condition {
        Condition::Current => 0,
        Condition::Unverified => 1,
        Condition::Historical => 2,
    }
}

#[allow(clippy::too_many_arguments)]
fn item(
    id: String,
    kind: &'static str,
    condition: Condition,
    title: String,
    detail: Option<String>,
    entity: Entity,
    route: Target,
    scope: &str,
    checked_at: f64,
    observed_at: Option<f64>,
    since: Option<f64>,
) -> Item {
    let (route, link) = page_at(route.0, route.1);
    Item {
        id,
        kind: kind.into(),
        attention: attention_of(kind),
        condition,
        title,
        detail,
        entity,
        route,
        link,
        scope: scope.to_owned(),
        checked_at,
        observed_at,
        since,
        revision: None,
        editor: None,
        editor_link: None,
    }
}

/// Where an item opens: a page and its text fields.
type Target = (Page, Vec<(&'static str, Field)>);

/// The page `page` with the text fields `fields`.
fn target(page: Page, fields: &[(&'static str, &str)]) -> Target {
    (
        page,
        fields
            .iter()
            .map(|&(name, value)| (name, Field::Text(value.to_owned())))
            .collect(),
    )
}

/// The route and the link text of a page with typed fields: the page with `fields`, or the page alone
/// when a value is one a route does not take.
pub(crate) fn page_at(
    page: Page,
    fields: Vec<(&'static str, Field)>,
) -> (Option<RouteView>, Option<String>) {
    match Route::at(page, fields, Limits::default())
        .or_else(|_| Route::at(page, Vec::new(), Limits::default()))
    {
        Ok(route) => (Some(route.view()), Some(route.to_uri())),
        Err(_) => (None, None),
    }
}

/// The scopes whose Reports a summary reads: the Operations and Stations it covers, and M's
/// unless it is about one Operation.
pub(crate) fn report_scopes<'a>(
    operations: impl IntoIterator<Item = &'a String>,
    stations: impl IntoIterator<Item = &'a BoardStation>,
    one_operation: bool,
) -> Vec<String> {
    let mut scopes: Vec<String> = operations
        .into_iter()
        .map(|operation| format!("operation:{operation}"))
        .chain(
            stations
                .into_iter()
                .map(|station| format!("station:{}", station.station_id)),
        )
        .collect();
    if !one_operation {
        scopes.push("m".to_owned());
    }
    scopes
}

/// What each Operation on the board is called, where it has a name.
pub(crate) fn names_of(board: &StationBoard) -> BTreeMap<String, String> {
    board
        .operations
        .iter()
        .filter_map(|operation| {
            operation
                .name
                .clone()
                .map(|name| (operation.operation_id.clone(), name))
        })
        .collect()
}

/// The name of Operation `id`, or the ID when it has none or is not known.
pub(crate) fn called(names: &BTreeMap<String, String>, id: &str) -> String {
    plain(names.get(id).map_or(id, String::as_str))
}

/// The Operations a summary looks in: those on the board, or the one asked for.
pub(crate) fn operations_of(board: &StationBoard, wanted: Option<&str>) -> BTreeSet<String> {
    let mut operations: BTreeSet<String> = board
        .operations
        .iter()
        .map(|operation| operation.operation_id.clone())
        .collect();
    if let Some(operation) = wanted {
        operations.retain(|candidate| candidate == operation);
        if board.operations.is_empty() {
            operations.insert(operation.to_owned());
        }
    }
    operations
}

/// Turns readable green-ink requests waiting on a person into attention items, skipping ones
/// currently waiting on the Agent.
fn push_green_ink(
    requests: Vec<ai6::ApprovalRequest>,
    operation: &str,
    names: &BTreeMap<String, String>,
    scope: &str,
    now: f64,
    asked: &mut BTreeSet<(String, String)>,
    found: &mut Vec<Item>,
) {
    for request in requests {
        asked.insert((operation.to_owned(), request.run.to_string()));
        if request.awaiting == ai6::Awaiting::Agent {
            continue;
        }
        let title = if request.question {
            format!(
                "Agent {} asks {} in Operation {}",
                plain(&request.agent),
                plain(request.title.as_deref().unwrap_or(&request.scope.target)),
                called(names, operation)
            )
        } else {
            format!(
                "Agent {} waits for green ink to {} {} in Operation {}",
                plain(&request.agent),
                plain(&request.scope.kind),
                plain(&request.scope.target),
                called(names, operation)
            )
        };
        let entity = Entity {
            kind: "approval".into(),
            id: request.id.clone(),
            operation_id: Some(operation.to_owned()),
            station_id: None,
        };
        found.push(item(
            format!("green_ink:{operation}:{}", request.id),
            "green_ink",
            Condition::Current,
            title,
            None,
            entity,
            target(
                Page::GreenInk,
                &[
                    ("operation_id", operation),
                    ("request_id", request.id.as_str()),
                ],
            ),
            scope,
            now,
            None,
            Some(request.requested_at),
        ));
    }
}

/// Text from a record or an Agent on one line, with nothing that renders as nothing.
pub(crate) fn plain(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

/// The revision a refusal names: the Station words it `configuration revision N: why`.
fn revision_of(reason: &str) -> Option<&str> {
    let rest = reason.strip_prefix("configuration revision ")?;
    let (revision, _) = rest.split_once(':')?;
    (!revision.is_empty() && revision.chars().all(|c| c.is_ascii_digit())).then_some(revision)
}

/// What identifies a refusal across the Station's report and its audit record (which cuts and
/// flattens the text): the revision when it names one, else the text.
fn refusal_key(reason: &str) -> String {
    revision_of(reason).map_or_else(|| plain(reason), str::to_owned)
}

/// Whether a refusal in the audit log still holds, from what the Station reports now.
fn history_of(
    station: &BoardStation,
    reports_config: bool,
    running: Option<&str>,
) -> (Condition, String) {
    if !station.healthy {
        return (
            Condition::Unverified,
            "(the Station is dark, so whether it still refuses could not be checked)".to_owned(),
        );
    }
    if !reports_config {
        return (
            Condition::Unverified,
            "(the Station does not report its configuration, so whether it still refuses could \
             not be checked)"
                .to_owned(),
        );
    }
    (
        Condition::Historical,
        running.map_or_else(
            || "(the Station now reports no refusal)".to_owned(),
            |revision| format!("(the Station now runs revision {revision} and reports no refusal)"),
        ),
    )
}

/// What a summary counted, for its headline.
#[derive(Default)]
struct Counts {
    /// Current items that wait for a person.
    needs: usize,
    current: usize,
    unverified: usize,
    historical: usize,
    omitted: usize,
}

fn headline(scope: &str, counts: Counts, gaps: &[String], coverage: &[Coverage]) -> String {
    let Counts {
        needs,
        current,
        unverified,
        historical,
        omitted,
    } = counts;
    let mut parts = Vec::new();
    if current == 0 && unverified == 0 && gaps.is_empty() {
        parts.push(format!("Nothing needs a person or a look now in {scope}."));
    } else if current == 0 && unverified == 0 {
        parts.push(format!(
            "Nothing found that needs a person or a look in {scope}, from what could be read."
        ));
    } else {
        let mut said = Vec::new();
        if needs > 0 {
            said.push(format!(
                "{needs} {} a person now",
                if needs == 1 { "needs" } else { "need" }
            ));
        }
        if current > needs {
            said.push(format!("{} worth a look", current - needs));
        }
        if unverified > 0 {
            said.push(format!("{unverified} could not be confirmed as current"));
        }
        parts.push(format!("In {scope}: {}.", said.join("; ")));
    }
    if historical > 0 {
        parts.push(format!(
            "{historical} past {} listed as historical, not current.",
            if historical == 1 {
                "condition is"
            } else {
                "conditions are"
            }
        ));
    }
    if omitted > 0 {
        parts.push(format!("{omitted} more were found than the summary lists."));
    }
    if !gaps.is_empty() {
        parts.push(format!("Could not be checked: {}.", gaps.join(", ")));
    }
    let hidden: Vec<&str> = coverage
        .iter()
        .filter(|read| !read.not_permitted.is_empty())
        .map(|read| read.label.as_ref())
        .collect();
    if !hidden.is_empty() {
        parts.push(format!(
            "Not visible to you, so not included: {}.",
            hidden.join(", ")
        ));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gap(label: &'static str) -> Coverage {
        Coverage {
            unavailable: vec!["all".to_owned()],
            ..Coverage::new("stations", label, 0.0)
        }
        .settle()
    }

    #[test]
    fn the_headline_never_says_clear_while_a_source_is_missing() {
        let said = headline(
            "All",
            Counts::default(),
            &["Stations".to_owned()],
            &[gap("Stations")],
        );
        assert!(
            !said.contains("Nothing needs a person or a look now"),
            "{said}"
        );
        assert!(said.contains("Could not be checked: Stations."), "{said}");
        let clear = headline("All", Counts::default(), &[], &[]);
        assert_eq!(clear, "Nothing needs a person or a look now in All.");
    }

    #[test]
    fn a_failed_read_keeps_its_cause_short_and_the_headline_names_it() {
        let Read::Unavailable(cause) = Read::<()>::of(Err(ApiError::unavailable())) else {
            panic!("an unavailable read");
        };
        assert_eq!(cause, "user access providers are unavailable");
        assert!(matches!(
            Read::<()>::of(Err(ApiError::forbidden())),
            Read::NotPermitted
        ));
        let mut read = Coverage::new("audit", "Audit", 0.0);
        read.gap("station:a".to_owned(), &cause, ai6::Limit::at(160));
        read.gap("station:b".to_owned(), "later", ai6::Limit::at(160));
        let read = read.settle();
        assert_eq!(read.status, "unavailable");
        assert_eq!(
            read.cause.as_deref(),
            Some(cause.as_str()),
            "the first cause"
        );
        assert_eq!(
            gap_label(&read),
            "Audit (station:a, station:b): user access providers are unavailable"
        );
        let said = headline("All", Counts::default(), &[gap_label(&read)], &[read]);
        assert!(said.contains("unavailable."), "{said}");
    }

    #[test]
    fn a_cause_is_cut_to_the_bound_and_kept_on_one_line() {
        let mut read = Coverage::new("audit", "Audit", 0.0);
        read.gap(
            "all".to_owned(),
            &format!("a\n{}", "x".repeat(400)),
            ai6::Limit::at(40),
        );
        let cause = read.cause.unwrap();
        assert!(cause.len() <= 40, "{cause}");
        assert!(!cause.contains('\n'), "{cause}");
    }

    #[test]
    fn a_source_is_unavailable_only_when_nothing_of_it_was_read() {
        assert_eq!(gap("Stations").status, "unavailable");
        let mut some = gap("Stations");
        some.checked.push("operation:G".to_owned());
        assert_eq!(some.settle().status, "partial");
        let mut hidden = Coverage::new("audit", "Audit", 0.0);
        hidden.not_permitted.push("all".to_owned());
        assert_eq!(hidden.settle().status, "not_permitted");
    }

    #[test]
    fn what_waits_on_a_person_is_told_from_what_is_worth_a_look() {
        for kind in [
            "green_ink",
            "check_waits",
            "secret_prompt",
            "held_brief",
            "mission_proposal",
            "assistant_proposal",
            "login_needs_person",
            "environment_unreviewed",
            "revocation_unread",
        ] {
            assert_eq!(attention_of(kind), Attention::NeedsPerson, "{kind}");
        }
        // A charge decides by default, and a fault is not a request.
        for kind in [
            "station_dark",
            "config_refused",
            "report",
            "charge_failed",
            "charge_lapsed",
            "charge_missing",
            "a_word_not_known",
        ] {
            assert_eq!(attention_of(kind), Attention::WorthALook, "{kind}");
        }
    }

    #[test]
    fn a_run_row_is_told_by_the_same_rule() {
        let run = |state, reason| run_attention(Some(state), reason);
        assert_eq!(
            run("blocked", Some("green-ink")),
            Some(Attention::NeedsPerson)
        );
        assert_eq!(run("verifying", None), Some(Attention::NeedsPerson));
        for state in ["stalled", "failed", "quarantined", "held"] {
            assert_eq!(run(state, None), Some(Attention::WorthALook), "{state}");
        }
        assert_eq!(run("blocked", Some("budget")), Some(Attention::WorthALook));
        assert_eq!(run("blocked", None), Some(Attention::WorthALook));
        for state in ["working", "queued", "done", "parked", "abandoned"] {
            assert_eq!(run(state, None), None, "{state}");
        }
        assert_eq!(run_attention(None, None), None);
    }

    #[test]
    fn a_refusal_is_known_by_its_revision_in_the_report_and_in_the_audit_text() {
        let reported = "configuration revision 78: the roster does not parse";
        let audited = "configuration revision 78: the roster does\nnot parse";
        assert_eq!(refusal_key(reported), refusal_key(audited));
        assert_eq!(revision_of(reported), Some("78"));
        assert_eq!(revision_of("configuration revision x: no"), None);
        assert_eq!(refusal_key("it broke"), "it broke");
    }
}
