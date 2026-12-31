//! What an Operation's charge reads of the Operations it keeps, and nothing else: find Missions,
//! see one with its brief and outcome, its attempts, the briefs held back, its timeline and the
//! green ink waiting.
//!
//! Every tool is read-only and works from the Operations the charge keeps; a Mission of
//! any other Operation answers as one that does not exist, and so does a Mission nobody
//! filed. Text that came from outside the Operation (a brief, an outcome, a held brief's name)
//! is fenced as data and cut at `[oversight] text_bytes`; the reads that cross an Operation are
//! the compartment tools'.

use serde::Serialize;

use super::decide::DecisionDesk;
use crate::bounds::Limit;
use crate::directorates::m::knowledge::fenced;
use crate::directorates::registry::approvals::{ApprovalRequest, ApprovalStatus, Reading};
use crate::directorates::registry::products::{MissionStatus, mission_status};
use crate::directorates::registry::runs::RunStatus;
use crate::directorates::registry::store::{BriefSearch, FiledBrief};
use crate::directorates::registry::timeline::{EventQuery, TimelineEvent};

/// What every Mission the charge may not read answers, whatever the reason.
const UNKNOWN_MISSION: &str = "unknown Mission";

/// What a search of the charge's Operation asks; every field is optional.
#[derive(Debug, Default)]
pub(in crate::station::server) struct Find {
    pub(in crate::station::server) text: Option<String>,
    pub(in crate::station::server) handle: Option<String>,
    pub(in crate::station::server) ticket: Option<String>,
    pub(in crate::station::server) agent: Option<String>,
    pub(in crate::station::server) state: Option<String>,
    pub(in crate::station::server) limit: Option<usize>,
}

/// Text as a tool shows it: whole, or cut with a mark and the length it had.
#[derive(Serialize)]
#[serde(untagged)]
enum Cut<'a> {
    Whole(&'a str),
    Cut {
        text: &'a str,
        cut: bool,
        bytes: usize,
    },
}

/// `text` within `limit` bytes, with a mark where it was cut.
fn cut(text: &str, limit: Limit) -> Cut<'_> {
    let bytes = limit.or_max();
    if text.len() <= bytes {
        return Cut::Whole(text);
    }
    let mut end = bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Cut::Cut {
        text: &text[..end],
        cut: true,
        bytes: text.len(),
    }
}

/// A Mission's status with the handle and the title a person gave it.
#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    status: MissionStatus,
    handle: String,
    title_untrusted: String,
}

#[derive(Serialize)]
struct Missions {
    missions: Vec<Row>,
    more: bool,
}

#[derive(Serialize)]
struct MissionRecord<'a> {
    #[serde(flatten)]
    row: Row,
    brief_untrusted: Cut<'a>,
    url: &'a Option<String>,
    outcome_untrusted: Option<Cut<'a>>,
}

#[derive(Serialize)]
struct Attempt<'a> {
    number: u32,
    handle: &'a Option<String>,
    status: RunStatus,
    state: Option<&'a str>,
    agent: Option<&'a str>,
    station: &'a str,
    opened_at: Option<f64>,
    closed_at: Option<f64>,
    lost: &'a Option<String>,
    decided: bool,
}

#[derive(Serialize)]
struct Attempts<'a> {
    mission: &'a str,
    attempts: Vec<Attempt<'a>>,
}

#[derive(Serialize)]
struct Held<'a> {
    /// The Operation, when it is one below the charge's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    operation: Option<String>,
    mission: String,
    handle: String,
    title_untrusted: String,
    source: &'a str,
    held_at: f64,
    kinds: Vec<String>,
    /// What each finding found, the proof of a landed hold among them: text from vetting and the
    /// tracker.
    findings: &'a [crate::directorates::m::vetting::Finding],
    /// Whether the Operation's charge may settle it: false for a screening hold, and wherever the
    /// Operation's rules or the profile in use leave held briefs to a person.
    yours: bool,
}

#[derive(Serialize)]
struct HeldBriefs<'a> {
    held: Vec<Held<'a>>,
    more: bool,
}

#[derive(Serialize)]
struct Timeline {
    events: Vec<TimelineEvent>,
    more: bool,
}

#[derive(Serialize)]
struct Pending<'a> {
    pending: Vec<RequestRow<'a>>,
    /// `N records unreadable: ids` when a stored request could not be decoded; never its text.
    #[serde(skip_serializing_if = "Option::is_none")]
    unreadable: Option<String>,
}

#[derive(Serialize)]
struct MissionApprovals<'a> {
    mission: &'a str,
    approvals: Vec<StatusRow<'a>>,
    /// `N records unreadable: ids` when a stored request could not be decoded; never its text.
    #[serde(skip_serializing_if = "Option::is_none")]
    unreadable: Option<String>,
}

/// One request of an Agent, as the charge reads it.
#[derive(Serialize)]
struct RequestRow<'a> {
    id: &'a str,
    mission: &'a str,
    agent: &'a str,
    kind: &'a str,
    target: &'a str,
    requested_at: f64,
    expires_at: f64,
    /// The Operation it was asked in.
    operation: &'a str,
}

/// A request with its decision, `null` while it waits.
#[derive(Serialize)]
struct StatusRow<'a> {
    #[serde(flatten)]
    request: RequestRow<'a>,
    decision: Option<crate::directorates::registry::approvals::Decision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    signer: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<f64>,
}

impl DecisionDesk {
    /// The `[oversight]` table as this Station runs it.
    fn read_limits(&self) -> crate::station::limits::OversightLimits {
        self.state.station.limits().oversight.clone()
    }

    /// `operation` when it is one below the charge's own.
    fn below(&self, operation: Option<&str>) -> Option<String> {
        operation
            .filter(|operation| *operation != self.operation)
            .map(str::to_owned)
    }

    /// The brief of the Mission `name` names (a UID or any handle), when the charge keeps its
    /// Operation.
    fn filed(&self, name: &str) -> Result<FiledBrief, String> {
        let intake = &self.state.intake;
        let key = match intake.resolve_mission(name) {
            Ok(Some(found)) => found.mission_id,
            _ => name.to_owned(),
        };
        intake
            .filed_brief(&key)
            .ok()
            .flatten()
            .filter(|filed| {
                let operation = filed.brief.operation.as_deref();
                operation.is_some_and(|operation| self.keeps(operation))
            })
            .ok_or_else(|| UNKNOWN_MISSION.to_owned())
    }

    fn row(&self, filed: &FiledBrief) -> Row {
        Row {
            status: mission_status(self.state.intake.as_ref(), filed),
            handle: filed.brief.shown_handle(),
            title_untrusted: filed.brief.display_name(256),
        }
    }

    fn page(&self, asked: Option<usize>) -> Result<usize, String> {
        let limits = self.read_limits();
        let page = asked.unwrap_or_else(|| usize::try_from(limits.page).unwrap_or(usize::MAX));
        if page == 0 || !limits.max_page.allows(page) {
            return Err(format!("a page is 1 to {} items", limits.max_page));
        }
        Ok(page)
    }

    /// The kept Operations' Missions that match, newest first, with their status and no brief.
    pub(in crate::station::server) fn search(&self, find: Find) -> Result<String, String> {
        let limits = self.read_limits();
        let page = self.page(find.limit)?;
        let given = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
        let mut search = BriefSearch {
            operation: Some(self.operation.clone()),
            text: given(find.text),
            handle: given(find.handle),
            ticket: given(find.ticket),
            agent: given(find.agent),
            state: given(find.state)
                .map(|state| state.parse::<crate::BriefState>())
                .transpose()
                .map_err(|unknown| unknown.to_string())?,
            scan: limits.scan,
        };
        if search
            .text
            .as_ref()
            .is_some_and(|text| !limits.text_bytes.allows(text.len()))
        {
            return Err(format!(
                "search text is at most {} bytes",
                limits.text_bytes
            ));
        }
        let kept = self.kept();
        let mut found = Vec::new();
        for operation in &kept {
            search.operation = Some(operation.clone());
            found.extend(
                self.state
                    .intake
                    .search_briefs(&search, page.saturating_add(1))
                    .map_err(|error| error.to_string())?,
            );
        }
        if kept.len() > 1 {
            found.sort_by(|a, b| b.brief.created.cmp(&a.brief.created));
        }
        let more = found.len() > page;
        let missions: Vec<Row> = found
            .iter()
            .take(page)
            .map(|filed| self.row(filed))
            .collect();
        Ok(fenced("search_missions", &Missions { missions, more }))
    }

    /// One Mission: its status, brief and outcome.
    pub(in crate::station::server) fn mission(&self, name: &str) -> Result<String, String> {
        let limits = self.read_limits();
        let filed = self.filed(name)?;
        let outcome = filed.outcome.as_ref().map(ToString::to_string);
        let answer = MissionRecord {
            row: self.row(&filed),
            brief_untrusted: cut(&filed.brief.body, limits.text_bytes),
            url: &filed.brief.url,
            outcome_untrusted: outcome.as_deref().map(|text| cut(text, limits.text_bytes)),
        };
        Ok(fenced("mission", &answer))
    }

    /// A Mission's attempts: each run's state, Agent and times, oldest first.
    pub(in crate::station::server) fn attempts(&self, name: &str) -> Result<String, String> {
        let filed = self.filed(name)?;
        let key = filed.brief.key();
        let mut runs: Vec<_> = self
            .state
            .intake
            .mission_runs(&key)
            .map_err(|error| error.to_string())?;
        runs.sort_by_key(|run| run.number);
        let attempts: Vec<Attempt<'_>> = runs
            .iter()
            .map(|run| Attempt {
                number: run.number,
                handle: &run.handle,
                status: run.status,
                state: run.result.as_ref().map(|result| result.state.as_str()),
                agent: run
                    .launch
                    .as_ref()
                    .and_then(|launch| launch.agent.as_deref()),
                station: &run.station,
                opened_at: run.opened_at,
                closed_at: run.closed_at,
                lost: &run.lost,
                decided: run.verdict.is_some(),
            })
            .collect();
        Ok(fenced(
            "mission_attempts",
            &Attempts {
                mission: &key,
                attempts,
            },
        ))
    }

    /// The briefs vetting is holding back for a person, newest first.
    pub(in crate::station::server) fn held(&self, limit: Option<usize>) -> Result<String, String> {
        let page = self.page(limit)?;
        let kept = self.kept();
        let mut found = Vec::new();
        for operation in &kept {
            let held = self
                .state
                .intake
                .held_briefs(operation, page.saturating_add(1))
                .map_err(|error| error.to_string())?;
            let may = self.may_settle_held().is_ok() && self.settles_held_in(operation).is_ok();
            found.extend(held.into_iter().map(|held| (operation.as_str(), may, held)));
        }
        if kept.len() > 1 {
            found.sort_by(|a, b| b.2.held_at.total_cmp(&a.2.held_at));
        }
        let more = found.len() > page;
        let held: Vec<Held<'_>> = found
            .iter()
            .take(page)
            .map(|(operation, may, held)| Held {
                operation: self.below(Some(operation)),
                mission: held.brief.key(),
                handle: held.brief.shown_handle(),
                title_untrusted: held.brief.display_name(256),
                source: &held.brief.source,
                held_at: held.held_at,
                kinds: held
                    .vetting
                    .kinds()
                    .iter()
                    .map(|kind| format!("{kind:?}"))
                    .collect(),
                findings: &held.vetting.findings,
                yours: *may
                    && held
                        .vetting
                        .kinds()
                        .iter()
                        .all(|kind| super::decide::CHARGE_HELD.contains(kind)),
            })
            .collect();
        Ok(fenced("held_briefs", &HeldBriefs { held, more }))
    }

    /// What happened to a Mission, or to the kept Operations, newest first.
    pub(in crate::station::server) fn timeline(
        &self,
        mission: Option<&str>,
        limit: Option<usize>,
    ) -> Result<String, String> {
        let page = self.page(limit)?;
        let (operations, key) = match mission {
            Some(name) => {
                let brief = self.filed(name)?.brief;
                let operation = brief.operation.clone().unwrap_or_default();
                (vec![operation], Some(brief.key()))
            }
            None => (self.kept(), None),
        };
        let mut events = Vec::new();
        for operation in operations {
            let mut asked = EventQuery::new(operation.as_str()).newest(page.saturating_add(1));
            if let Some(key) = &key {
                asked = asked.mission(key.clone());
            }
            events.extend(
                self.state
                    .intake
                    .find_events(&asked)
                    .map_err(|error| error.to_string())?,
            );
        }
        events.sort_by(|a, b| b.at.total_cmp(&a.at));
        let more = events.len() > page;
        events.truncate(page);
        Ok(fenced("timeline", &Timeline { events, more }))
    }

    fn pending(&self, operation: &str) -> Result<Reading<ApprovalRequest>, String> {
        self.state
            .intake
            .pending_approvals_reading(operation, self.state.clock.now() as f64)
            .map_err(|error| error.to_string())
    }

    /// The green ink waiting for a decision in the kept Operations, or every request a Mission's
    /// Agents made with its decision.
    pub(in crate::station::server) fn approvals(
        &self,
        mission: Option<&str>,
    ) -> Result<String, String> {
        let now = self.state.clock.now() as f64;
        match mission {
            Some(name) => {
                let brief = self.filed(name)?.brief;
                let (key, operation) = (brief.key(), brief.operation.unwrap_or_default());
                let reading = self
                    .state
                    .intake
                    .mission_approvals_reading(&operation, &key, now)
                    .map_err(|error| error.to_string())?;
                let unreadable = reading.notice();
                let approvals = reading.rows.iter().map(status_row).collect();
                Ok(fenced(
                    "approvals",
                    &MissionApprovals {
                        mission: &key,
                        approvals,
                        unreadable,
                    },
                ))
            }
            None => {
                let readings = self
                    .kept()
                    .iter()
                    .map(|operation| self.pending(operation))
                    .collect::<Result<Vec<_>, _>>()?;
                let notices: Vec<String> = readings.iter().filter_map(Reading::notice).collect();
                let unreadable = (!notices.is_empty()).then(|| notices.join("; "));
                let pending = readings
                    .iter()
                    .flat_map(|reading| reading.rows.iter().map(request_row))
                    .collect();
                Ok(fenced(
                    "approvals",
                    &Pending {
                        pending,
                        unreadable,
                    },
                ))
            }
        }
    }
}

fn request_row(request: &ApprovalRequest) -> RequestRow<'_> {
    RequestRow {
        id: &request.id,
        mission: request.mission.as_str(),
        agent: &request.agent,
        kind: &request.scope.kind,
        target: &request.scope.target,
        requested_at: request.requested_at,
        expires_at: request.expires_at,
        operation: &request.operation,
    }
}

fn status_row(status: &ApprovalStatus) -> StatusRow<'_> {
    match status {
        ApprovalStatus::Pending(request) => StatusRow {
            request: request_row(request),
            decision: None,
            signer: None,
            at: None,
        },
        ApprovalStatus::Decided(approval) => StatusRow {
            request: request_row(&approval.request),
            decision: Some(approval.decision),
            signer: Some(&approval.signer),
            at: Some(approval.at),
        },
    }
}

#[cfg(all(test, feature = "cables-mcp"))]
#[path = "oversight_tests.rs"]
mod tests;
