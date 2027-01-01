//! What a charge's area holds: its Missions by state, the ones that are stuck, and whether it has
//! any open work.
//!
//! The Registry's Run records and queue say where each Mission stands for every scope: M's charge
//! reads all of them, an Operation's its Operation's, a Station's the Runs of that Station. A
//! Mission is stuck when it stands where nothing is going to move it: `working` with no Run
//! holding it, `verifying` or `queued` for long, `blocked` or `held` for long. Every threshold is
//! a setting of the charge, with no floor, and `none` turns it off.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;

use super::super::{DaemonState, unix_now};
use super::standing::{About, Standing};
use crate::directorates::m::charges::{Charge, ChargeScope, EVERY_STATION_SCOPE};
use crate::directorates::m::roster::Roster;
use crate::directorates::registry::reports::{
    Report, ReportCondition, ReportFiler, ReportFilter, ReportScope, ReportState,
};
use crate::directorates::registry::runs::{RunQuery, RunRecord, RunStatus, heal_superseded};
use crate::directorates::registry::store::Brief;
use crate::wire::CoverageState;

/// The states a Mission is over in.
fn is_over(state: &str) -> bool {
    matches!(state, "done" | "failed" | "abandoned" | "blown")
}

/// A Mission of a charge's area, as its latest Run and the queue say it stands.
#[derive(Debug, Clone)]
pub(in crate::station::server) struct MissionView {
    pub(in crate::station::server) mission: String,
    pub(in crate::station::server) handle: Option<String>,
    pub(in crate::station::server) operation: Option<String>,
    pub(in crate::station::server) station: Option<String>,
    pub(in crate::station::server) agent: Option<String>,
    /// `working`, `blocked`, `stalled`, `parked`, `held`, `verifying`, `queued` and the rest of
    /// the Run states, as the latest Run reports them.
    pub(in crate::station::server) state: String,
    /// The latest Run's number, 0 for a Mission that has none.
    pub(in crate::station::server) number: u32,
    /// The latest Run's ID.
    pub(in crate::station::server) run: Option<String>,
    /// When it came to stand there, as Unix seconds, when the Registry says.
    pub(in crate::station::server) since: Option<f64>,
    /// Whether the latest Run is closed, or its lease lapsed: nothing holds the Mission.
    pub(in crate::station::server) unheld: bool,
    /// Whether a verdict has been recorded on the latest Run.
    pub(in crate::station::server) decided: bool,
    /// Why it stands there, when AI6 knows (a lost Run's cause, a block's code).
    #[cfg(feature = "cables-mcp")]
    pub(in crate::station::server) reason: Option<String>,
}

/// One reason a Mission, or a charge, is judged stuck.
#[derive(Debug, Clone)]
pub(in crate::station::server) struct Stuck {
    /// `run-lost`, `verifying`, `queued`, `blocked`, `held`, `charge-lapsed`, `charge-failing` or
    /// `charge-wake-missed`, `charge-missing`, `charge-unstartable` or `charge-unclaimed`.
    pub(in crate::station::server) condition: &'static str,
    pub(in crate::station::server) since: f64,
    pub(in crate::station::server) why: String,
    /// What the charge remembers it by, so it is told once.
    pub(in crate::station::server) key: String,
    pub(in crate::station::server) view: Option<MissionView>,
    /// The scope of a charge that is stuck.
    pub(in crate::station::server) charge: Option<String>,
}

/// What a charge's area holds now.
#[derive(Debug, Default)]
pub(in crate::station::server) struct Survey {
    pub(in crate::station::server) missions: Vec<MissionView>,
    pub(in crate::station::server) stuck: Vec<Stuck>,
    /// Reports of the area not yet assessed.
    pub(in crate::station::server) open_reports: usize,
    /// The notices the charge filed itself that it has yet to settle. They are open work for its
    /// timer, and never part of `open_reports`.
    pub(in crate::station::server) own_notices: Vec<OwnNotice>,
}

impl Survey {
    /// Whether the area has work that is open: a Mission that is not over, a Report not yet
    /// assessed, a notice the charge filed that it has yet to settle.
    pub(in crate::station::server) fn has_open_work(&self) -> bool {
        !self.missions.is_empty() || self.open_reports > 0 || !self.own_notices.is_empty()
    }

    /// Whether the charge's own notices are the only open work its timer is for.
    pub(in crate::station::server) fn only_notices_open(&self) -> bool {
        self.missions.is_empty() && self.open_reports == 0 && !self.own_notices.is_empty()
    }

    /// A digest of the notices and how what they are about stands: equal while nothing about
    /// them changed (times of reading are not part of it).
    pub(in crate::station::server) fn notices_digest(&self) -> u64 {
        notices_digest(&self.own_notices)
    }

    /// A short health summary of the area: counts by state, the oldest Mission that is not over.
    pub(in crate::station::server) fn summary(&self) -> AreaSummary {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for view in &self.missions {
            *counts.entry(view.state.clone()).or_default() += 1;
        }
        let oldest = self
            .missions
            .iter()
            .filter(|view| view.since.is_some())
            .min_by(|a, b| a.since.unwrap_or(0.0).total_cmp(&b.since.unwrap_or(0.0)));
        AreaSummary {
            missions_by_state: counts,
            oldest_open: oldest.map(|view| OldestOpen {
                mission: view.mission.clone(),
                handle: view.handle.clone(),
                state: view.state.clone(),
                since: view.since,
            }),
            reports_unassessed: self.open_reports,
            stuck_now: self.stuck.len(),
            notices_to_settle: notices_to_settle(self.own_notices.clone()),
        }
    }
}

/// The digest of `notices`: their IDs and how what each names stands, never the times.
pub(in crate::station::server) fn notices_digest(notices: &[OwnNotice]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for notice in notices {
        notice.id.hash(&mut hasher);
        if let Some(about) = &notice.about {
            about.state_hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// What a timer wake says of the notices a charge filed and has yet to settle, when it has any.
pub(in crate::station::server) fn notices_to_settle(
    notices: Vec<OwnNotice>,
) -> Option<NoticesToSettle> {
    (!notices.is_empty()).then_some(NoticesToSettle {
        notices,
        how: "These are notices you filed that are still open and tied to no condition AI6 \
              tracks. Each says in `about` how the Stations and Missions it names stand now, \
              read when this event was built (`as_of`). Judge each by that, never by what you \
              remember or by what the notice says: a Station shown as alive has checked in \
              again, however long ago the notice said it had not. When what it told is handled, \
              close it with assess_report and no_action, giving the reason you read in `about`. \
              When it still stands, leave it open and do not file another notice about it.",
    })
}

/// A short health summary of the area, which a timer wake carries.
#[derive(Debug, Clone, Serialize)]
pub(in crate::station::server) struct AreaSummary {
    missions_by_state: BTreeMap<String, usize>,
    oldest_open: Option<OldestOpen>,
    reports_unassessed: usize,
    stuck_now: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    notices_to_settle: Option<NoticesToSettle>,
}

impl AreaSummary {
    /// The summary with its notices read again: what a timer wake carries is read when the wake
    /// is built, not when the area was last looked at.
    pub(in crate::station::server) fn with_notices(mut self, notices: Vec<OwnNotice>) -> Self {
        self.notices_to_settle = notices_to_settle(notices);
        self
    }
}

/// The notices a charge filed that stay open, which its timer wake names so the turn has the IDs.
#[derive(Debug, Clone, Serialize)]
pub(in crate::station::server) struct NoticesToSettle {
    notices: Vec<OwnNotice>,
    how: &'static str,
}

/// A notice a charge filed and has yet to settle.
#[derive(Debug, Clone, Serialize)]
pub(in crate::station::server) struct OwnNotice {
    /// The Report's ID, which `assess_report` takes; the words are read with `read_report`.
    pub(in crate::station::server) id: String,
    pub(in crate::station::server) kind: String,
    /// When it was filed, as Unix seconds.
    pub(in crate::station::server) filed_at: f64,
    /// How what it names stands now, when it names a Station or a Mission.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::station::server) about: Option<About>,
}

/// The Mission of the area that has stood longest and is not over.
#[derive(Debug, Clone, Serialize)]
struct OldestOpen {
    mission: String,
    handle: Option<String>,
    state: String,
    since: Option<f64>,
}

/// Whether the charge `charge` assesses Reports of `scope`: M's charge the `m` scope and any scope
/// whose own charge the roster does not hold, a Station's charge its own Station's. (An Operation's
/// charge assesses its Operation's with its decision tools, and M's the global scope's proposals.)
pub(in crate::station::server) fn covers(
    state: &DaemonState,
    charge: &ChargeScope,
    scope: &ReportScope,
) -> bool {
    let current = state.current();
    match (charge, scope) {
        (ChargeScope::M, ReportScope::M) => true,
        (ChargeScope::M, ReportScope::Operation(operation)) => {
            current.roster.charge_keeper(operation).is_none()
        }
        (ChargeScope::M, ReportScope::Station(station)) => {
            current.roster.station_charge(station).is_none()
        }
        (ChargeScope::Station(own), ReportScope::Station(station)) => own == station,
        _ => false,
    }
}

/// The open Reports of the scopes `charge` covers, oldest first. Blocks.
pub(in crate::station::server) fn open_covered(
    state: &DaemonState,
    charge: &ChargeScope,
) -> Vec<Report> {
    let filter = ReportFilter::all().in_state(ReportState::Open);
    let filter = match charge {
        ChargeScope::Station(station) => filter.in_scope(ReportScope::Station(station.clone())),
        ChargeScope::M => filter,
        ChargeScope::Operation(_) | ChargeScope::EveryStation => return Vec::new(),
    };
    let mut open: Vec<Report> = state
        .intake
        .reports(&filter)
        .unwrap_or_default()
        .into_iter()
        .filter(|report| covers(state, charge, &report.scope))
        .collect();
    open.sort_by(|a, b| a.created.total_cmp(&b.created));
    open
}

/// Whether the charge of Operation `own` keeps `operation` on `roster`: its own always, else one
/// below it with no charge nearer.
pub(in crate::station::server) fn keeps(roster: &Roster, own: &str, operation: &str) -> bool {
    operation == own || roster.charge_keeper(operation) == Some(own)
}

/// The Operations the charge of `own` keeps on `roster`, its own first.
pub(in crate::station::server) fn kept(roster: &Roster, own: &str) -> Vec<String> {
    let mut kept = vec![own.to_owned()];
    kept.extend(
        roster
            .charge_keeps(own)
            .into_iter()
            .filter(|operation| *operation != own)
            .map(str::to_owned),
    );
    kept
}

/// Whether `view` belongs to the area of `scope`.
fn in_scope(
    roster: &Roster,
    scope: &ChargeScope,
    operation: Option<&str>,
    station: Option<&str>,
) -> bool {
    match scope {
        ChargeScope::M => true,
        ChargeScope::Operation(own) => {
            operation.is_some_and(|operation| keeps(roster, own, operation))
        }
        ChargeScope::Station(own) => station == Some(own.as_str()),
        ChargeScope::EveryStation => false,
    }
}

/// When a queued brief was accepted, as Unix seconds.
fn queued_since(brief: &Brief) -> Option<f64> {
    brief
        .provenance
        .as_ref()
        .map(|provenance| provenance.received_at as f64)
        .or_else(|| {
            time::OffsetDateTime::parse(
                &brief.created,
                &time::format_description::well_known::Rfc3339,
            )
            .ok()
            .map(|at| at.unix_timestamp() as f64)
        })
}

/// The view of a Mission from its latest Run `run`, `now` being Unix seconds.
pub(in crate::station::server) fn run_view(
    run: &RunRecord,
    queued: bool,
    now: f64,
) -> Option<MissionView> {
    let reported = run
        .result
        .as_ref()
        .map_or("working", |result| result.state.as_str());
    let closed = run.status.is_closed();
    if is_over(reported) && closed && !queued {
        return None;
    }
    let lapsed = run.status == RunStatus::Active && !run.leased_at(now);
    // A lost Run reports its Mission queued; with nothing in the queue it is queued nowhere.
    let state = if queued {
        "queued"
    } else if closed && reported == "queued" {
        "working"
    } else {
        reported
    };
    let since = if closed {
        run.closed_at
    } else if lapsed {
        Some(run.lease_expires)
    } else {
        None
    };
    Some(MissionView {
        mission: run.mission_id.clone(),
        handle: run
            .handle
            .as_deref()
            .map(|handle| {
                handle
                    .rsplit_once('.')
                    .map_or(handle, |(mission, _)| mission)
            })
            .map(str::to_owned),
        operation: run.operation.clone(),
        station: Some(run.station.clone()),
        agent: run.launch.as_ref().and_then(|launch| launch.agent.clone()),
        state: state.to_owned(),
        number: run.number,
        run: Some(run.id.clone()),
        since,
        unheld: closed || lapsed,
        decided: run.verdict.is_some(),
        #[cfg(feature = "cables-mcp")]
        reason: run
            .lost
            .clone()
            .or_else(|| run.result.as_ref().and_then(|result| result.reason.clone())),
    })
}

/// [`heal_superseded`] for the Runs of one read, audited under `actor`.
fn heal(
    state: &DaemonState,
    records: &[RunRecord],
    queued: impl Fn(&str) -> bool,
    in_area: impl Fn(&RunRecord) -> bool,
    actor: &str,
) -> usize {
    heal_superseded(
        state.intake.as_ref(),
        records,
        queued,
        in_area,
        actor,
        &format!("station:{}", state.station_id),
        state.clock.now() as f64,
    )
}

/// Each Mission's latest Run and every Run that does not report an end: what says how each
/// Mission stands and which earlier Run still reports work. Blocks.
fn latest_and_unsettled(state: &DaemonState) -> std::io::Result<Vec<RunRecord>> {
    let mut records = state.intake.find_runs(&RunQuery::new().latest())?;
    records.extend(state.intake.find_runs(&RunQuery::new().unsettled())?);
    records.sort_by(|left, right| left.id.cmp(&right.id));
    records.dedup_by(|left, right| left.id == right.id);
    Ok(records)
}

/// [`heal_superseded`] over every Mission of the Registry, once when the Station starts. Blocks.
pub(in crate::station::server) fn heal_at_start(state: &DaemonState) {
    let (records, queue) = match (latest_and_unsettled(state), state.intake.list_new()) {
        (Ok(records), Ok(queue)) => (records, queue),
        (Err(error), _) | (_, Err(error)) => {
            tracing::warn!(%error, "Run records were not checked for stale results");
            return;
        }
    };
    let waiting: std::collections::BTreeSet<String> =
        queue.iter().map(|brief| brief.key().to_owned()).collect();
    heal(
        state,
        &records,
        |mission| waiting.contains(mission),
        |_| true,
        &format!("station:{}", state.station_id),
    );
}

/// The Missions of `scope` that are not over, from the Run records and the queue. Blocks.
pub(in crate::station::server) fn missions(
    state: &DaemonState,
    scope: &ChargeScope,
    now: f64,
) -> std::io::Result<Vec<MissionView>> {
    let queue = state.intake.list_new()?;
    let queued: BTreeMap<String, &Brief> = queue
        .iter()
        .map(|brief| (brief.key().to_owned(), brief))
        .collect();
    let records = latest_and_unsettled(state)?;
    let roster = state.current().roster;
    // The same read that finds the latest Runs finds the Missions that ended while an earlier
    // Run still reports work.
    heal(
        state,
        &records,
        |mission| queued.contains_key(mission),
        |run| {
            let station = Some(run.station.as_str());
            in_scope(&roster, scope, run.operation.as_deref(), station)
        },
        &format!("charge:{scope}"),
    );
    let mut latest: BTreeMap<String, RunRecord> = BTreeMap::new();
    for record in records {
        match latest.get(&record.mission_id) {
            Some(held) if held.number >= record.number => {}
            _ => {
                latest.insert(record.mission_id.clone(), record);
            }
        }
    }
    let mut views = Vec::new();
    for (mission, run) in &latest {
        let waiting = queued.contains_key(mission);
        if let Some(mut view) = run_view(run, waiting, now) {
            if waiting {
                view.since = view
                    .since
                    .or_else(|| queued.get(mission).and_then(|brief| queued_since(brief)));
            }
            let (operation, station) = (view.operation.as_deref(), view.station.as_deref());
            if in_scope(&roster, scope, operation, station) {
                views.push(view);
            }
        }
    }
    // Queued Missions that have no Run yet belong to no Station; a Station's charge has none.
    if !matches!(scope, ChargeScope::Station(_)) {
        for brief in &queue {
            if latest.contains_key(&brief.key()) {
                continue;
            }
            let operation = brief.operation.clone();
            if in_scope(&roster, scope, operation.as_deref(), None) {
                views.push(MissionView {
                    mission: brief.key().to_owned(),
                    handle: brief.handle.clone(),
                    operation,
                    station: None,
                    agent: brief.agent.clone(),
                    state: "queued".to_owned(),
                    number: 0,
                    run: None,
                    since: queued_since(brief),
                    unheld: true,
                    decided: false,
                    #[cfg(feature = "cables-mcp")]
                    reason: None,
                });
            }
        }
    }
    Ok(views)
}

/// The conditions `view` is stuck in, by `charge`'s thresholds. `first_seen` remembers when a
/// Mission was first seen blocked, which the Registry does not date.
fn judge(
    view: &MissionView,
    charge: &Charge,
    now: f64,
    first_seen: &mut BTreeMap<String, f64>,
    live_stations: usize,
) -> Option<Stuck> {
    let settings = &charge.settings;
    let run = view.run.as_deref().unwrap_or("queue");
    let key = |condition: &str| format!("stuck:{condition}:{}:{}:{run}", view.mission, view.number);
    let quiet = |since: f64| now - since;
    let past = |after: crate::bounds::TimeLimit, since: f64| {
        after
            .get()
            .is_some_and(|after| quiet(since) >= after.as_secs_f64())
    };
    let stuck = |condition: &'static str, since: f64, why: String| Stuck {
        condition,
        since,
        why,
        key: key(condition),
        view: Some(view.clone()),
        charge: None,
    };
    match view.state.as_str() {
        "queued" => {
            let since = view.since?;
            past(settings.stuck_queued_after, since).then(|| {
                stuck(
                    "queued",
                    since,
                    format!(
                        "it has waited in the queue for {}s and {live_stations} Station(s) are \
                         checking in; none has taken it",
                        quiet(since) as u64
                    ),
                )
            })
        }
        "verifying" => {
            let since = match view.since {
                Some(since) => since,
                None => *first_seen.entry(key("verifying")).or_insert(now),
            };
            past(settings.stuck_verifying_after, since).then(|| {
                stuck(
                    "verifying",
                    since,
                    format!(
                        "it has waited {}s for its outcome to be verified{}",
                        quiet(since) as u64,
                        if view.decided {
                            "; a verdict is recorded, its Station has not settled it"
                        } else {
                            ""
                        }
                    ),
                )
            })
        }
        "held" | "blocked" => {
            let condition = if view.state == "held" {
                "held"
            } else {
                "blocked"
            };
            let since = match view.since {
                Some(since) => since,
                None => *first_seen.entry(key(condition)).or_insert(now),
            };
            past(settings.stuck_blocked_after, since).then(|| {
                stuck(
                    condition,
                    since,
                    format!("it has been {condition} for {}s", quiet(since) as u64),
                )
            })
        }
        "parked" | "quarantined" | "stalled" => None,
        _ => {
            // Working, or any state a Run reports as under way: stuck when nothing holds it.
            if !view.unheld {
                return None;
            }
            let since = view.since?;
            past(settings.stuck_run_lost_after, since).then(|| {
                stuck(
                    "run-lost",
                    since,
                    format!(
                        "it stands {} but no Run holds it for {}s",
                        view.state,
                        quiet(since) as u64
                    ),
                )
            })
        }
    }
}

/// What M's survey remembers of a gap it has seen, so each is told once and only after
/// `stuck_charge_after`: the keys of [`Survey`]'s `first_seen` that start with this.
const GAP: &str = "gap:";

/// When the gap `key` was first seen, remembering that it still stands.
fn gap_since(
    first_seen: &mut BTreeMap<String, f64>,
    standing: &mut Vec<String>,
    key: String,
    now: f64,
) -> f64 {
    standing.push(key.clone());
    *first_seen.entry(key).or_insert(now)
}

/// The charge `scope` as the roster keeps it: its own record, or for a Station the template.
pub(super) fn charge_in_force(state: &DaemonState, scope: &str) -> Option<Charge> {
    let current = state.current();
    let roster = &current.roster;
    roster.charges().get(scope).cloned().or_else(|| {
        scope
            .strip_prefix("station:")
            .and_then(|station| roster.station_charge(station))
    })
}

/// When the run of failed turns the record counts began: the oldest of the last `failed_turns`
/// turns in its logbook.
fn failing_since(record: &crate::directorates::registry::charges::ChargeRecord) -> Option<f64> {
    let turns: Vec<f64> = record
        .logbook
        .iter()
        .filter(|entry| entry.kind == "turn" || entry.kind == "turn-refused")
        .map(|entry| entry.at)
        .collect();
    let count = (record.failed_turns as usize).min(turns.len());
    turns
        .len()
        .checked_sub(count)
        .and_then(|from| turns.get(from))
        .copied()
}

/// The other charges that are not kept, for M's charge, each behind `stuck_charge_after`: a lease
/// that lapsed (naming the Station that held it, and when that went dark), turns that failed or
/// took no action as often as the charge's own `failing_after`, a Station with no charge, a
/// charge whose Agent no Station can start, and a charge no Station ever claimed.
fn charges_stuck(
    state: &DaemonState,
    charge: &Charge,
    now: f64,
    first_seen: &mut BTreeMap<String, f64>,
) -> Vec<Stuck> {
    let mut standing = Vec::new();
    let found = charges_not_kept(state, charge, now, first_seen, &mut standing);
    first_seen.retain(|key, _| !key.starts_with(GAP) || standing.contains(key));
    found
}

fn charges_not_kept(
    state: &DaemonState,
    charge: &Charge,
    now: f64,
    first_seen: &mut BTreeMap<String, f64>,
    standing: &mut Vec<String>,
) -> Vec<Stuck> {
    let Some(after) = charge.settings.stuck_charge_after.get() else {
        return Vec::new();
    };
    let after = after.as_secs_f64();
    let own = charge.scope.to_string();
    let Ok(records) = state.intake.charges() else {
        return Vec::new();
    };
    let current = state.current();
    // Every Station known, and the age that makes one dark.
    let known = state.intake.stations(Duration::MAX).unwrap_or_default();
    let dark_after = state
        .intake
        .limits()
        .stations
        .gone_dark_after
        .0
        .as_secs_f64();
    let dark_for = |station: &str| {
        known
            .iter()
            .find(|record| record.station() == station)
            .filter(|record| now - record.seen() > dark_after)
            .map(|record| (now - record.seen()) as u64)
    };
    let mut wanted: Vec<String> = current
        .roster
        .charges()
        .keys()
        .filter(|scope| scope.as_str() != EVERY_STATION_SCOPE)
        .cloned()
        .collect();
    for record in &known {
        if let Some(kept) = current.roster.station_charge(record.station()) {
            let scope = kept.scope.to_string();
            if !wanted.contains(&scope) {
                wanted.push(scope);
            }
        }
    }
    // A lease that lapsed and a wake that was missed while a Station is off are that, not a fault
    // to wake M for, until it is on.
    let stopped = crate::station::server::stopped::Stopped::read(state);
    let mut stuck = Vec::new();
    for record in records
        .iter()
        .filter(|record| record.scope != own && wanted.contains(&record.scope))
    {
        if record.lease_expires < now && now - record.lease_expires >= after {
            if stopped.silent_since(&record.station, record.lease_expires) {
                continue;
            }
            let dark = dark_for(&record.station)
                .map(|secs| format!("; Station {} went dark {secs}s ago", record.station))
                .unwrap_or_else(|| format!("; Station {} held it", record.station));
            stuck.push(Stuck {
                condition: "charge-lapsed",
                since: record.lease_expires,
                why: format!(
                    "its lease lapsed {}s ago: no Station is running the charge{dark}",
                    (now - record.lease_expires) as u64
                ),
                key: format!(
                    "stuck:charge-lapsed:{}:{}",
                    record.scope, record.lease_expires
                ),
                view: None,
                charge: Some(record.scope.clone()),
            });
            continue;
        }
        let kept = charge_in_force(state, &record.scope);
        // A charge holding its lease whose next timer wake passed its own `wake_missed_after`
        // ago with no turn begun: evidence for M, not a restart.
        let grace = kept
            .as_ref()
            .and_then(|charge| charge.settings.wake_missed_after.get());
        // It is not woken before the wait its last failure set is over, as at an account's limit.
        let held_until = record.failing.as_ref().map_or(0.0, |it| it.retry_after);
        if let (Some(due), Some(grace)) = (record.next_wake.map(|due| due.max(held_until)), grace) {
            let overdue = due + grace.as_secs_f64();
            if record.lease_expires > now
                && record.running_since.is_none()
                && now > overdue
                && now - overdue >= after
                && !stopped.silent_since(&record.station, overdue)
            {
                stuck.push(Stuck {
                    condition: "charge-wake-missed",
                    since: due,
                    why: format!(
                        "its next wake was due {}s ago and no turn started",
                        (now - due) as u64
                    ),
                    key: format!("stuck:charge-wake-missed:{}:{due}", record.scope),
                    view: None,
                    charge: Some(record.scope.clone()),
                });
                continue;
            }
        }
        // Turns in a row that failed or took no action (a wake that needs a tool and used none
        // counts), as often as the charge's own `failing_after`.
        let failing = kept
            .as_ref()
            .and_then(|charge| charge.settings.failing_after.get())
            .filter(|failing| record.failed_turns > 0 && u64::from(record.failed_turns) >= *failing)
            .and_then(|_| failing_since(record))
            .map(|since| {
                (
                    since,
                    format!(
                        "its last {} turns failed or took no action",
                        record.failed_turns
                    ),
                )
            });
        let refused = || {
            record
                .logbook
                .iter()
                .rev()
                .find(|entry| entry.kind == "turn" || entry.kind == "turn-refused")
                .filter(|entry| entry.kind == "turn-refused")
                .filter(|_| record.running_since.is_none())
                .map(|entry| {
                    (
                        entry.at.max(held_until),
                        "its last turn did not run".to_owned(),
                    )
                })
        };
        if let Some((since, why)) = failing.or_else(refused)
            && now - since >= after
        {
            stuck.push(Stuck {
                condition: "charge-failing",
                since,
                why,
                key: format!("stuck:charge-failing:{}:{since}", record.scope),
                view: None,
                charge: Some(record.scope.clone()),
            });
        }
    }
    // A Station with no charge, or one whose Agent it cannot start.
    for record in known
        .iter()
        .filter(|record| stopped.mark(record.station()).is_none())
    {
        let scope = format!("station:{}", record.station());
        let dark = dark_for(record.station())
            .map(|secs| format!("; the Station is dark, last seen {secs}s ago"))
            .unwrap_or_default();
        let reported = record
            .check_in()
            .charge_coverage
            .iter()
            .find(|cover| cover.scope == scope);
        let missing = current.roster.station_charge(record.station()).is_none()
            || (dark.is_empty()
                && reported.is_some_and(|cover| cover.state == CoverageState::Missing));
        if missing {
            let since = gap_since(first_seen, standing, format!("{GAP}missing:{scope}"), now);
            if now - since >= after {
                stuck.push(Stuck {
                    condition: "charge-missing",
                    since,
                    why: format!(
                        "Station {} has no charge: there is no `{scope}` record and no \
                         `{EVERY_STATION_SCOPE}` template{dark}",
                        record.station()
                    ),
                    key: format!("stuck:charge-missing:{scope}"),
                    view: None,
                    charge: Some(scope),
                });
            }
            continue;
        }
        if let Some(cover) = reported.filter(|cover| cover.state == CoverageState::Unstartable) {
            let since = gap_since(
                first_seen,
                standing,
                format!("{GAP}unstartable:{scope}"),
                now,
            );
            if now - since >= after {
                stuck.push(Stuck {
                    condition: "charge-unstartable",
                    since,
                    why: format!(
                        "{}; Agent {}, handlers it lacks: {}{dark}",
                        cover.why,
                        cover.agent.as_deref().unwrap_or("none"),
                        if cover.lacks.is_empty() {
                            "none".to_owned()
                        } else {
                            cover.lacks.join(", ")
                        }
                    ),
                    key: format!(
                        "stuck:charge-unstartable:{scope}:{}",
                        cover.agent.as_deref().unwrap_or_default()
                    ),
                    view: None,
                    charge: Some(scope),
                });
            }
        }
    }
    // A roster charge no Station ever claimed: an Operation's, or a live Station's own.
    for scope in &wanted {
        let station = scope.strip_prefix("station:");
        let claimable = scope != &own
            && match station {
                Some(station) => known
                    .iter()
                    .any(|record| record.station() == station && dark_for(station).is_none()),
                None => true,
            };
        if !claimable || records.iter().any(|record| &record.scope == scope) {
            continue;
        }
        let since = gap_since(first_seen, standing, format!("{GAP}unclaimed:{scope}"), now);
        if now - since >= after {
            let mut why = format!(
                "no Station has claimed it in the {}s since it was first seen",
                (now - since) as u64
            );
            if let Some(reason) = super::unclaimed_reason(state, scope) {
                why.push_str("; ");
                why.push_str(&reason);
            }
            stuck.push(Stuck {
                condition: "charge-unclaimed",
                since,
                why,
                key: format!("stuck:charge-unclaimed:{scope}"),
                view: None,
                charge: Some(scope.clone()),
            });
        }
    }
    stuck
}

/// Reads the area of `charge`: its Missions, what is stuck in them and its open Reports. Blocks.
pub(in crate::station::server) fn survey(
    state: &DaemonState,
    charge: &Charge,
    first_seen: &mut BTreeMap<String, f64>,
    now: f64,
) -> Survey {
    let missions = match missions(state, &charge.scope, now) {
        Ok(missions) => missions,
        Err(error) => {
            tracing::warn!("charge {}: Missions unreadable: {error}", charge.scope);
            return Survey::default();
        }
    };
    let live_stations = state
        .intake
        .stations(state.intake.limits().stations.gone_dark_after.0)
        .map_or(0, |stations| stations.len());
    // What was blocked and is no more starts its clock again.
    let blocked: Vec<String> = missions
        .iter()
        .filter(|view| matches!(view.state.as_str(), "blocked" | "held" | "verifying"))
        .map(|view| {
            format!(
                "stuck:{}:{}:{}:{}",
                view.state,
                view.mission,
                view.number,
                view.run.as_deref().unwrap_or("queue")
            )
        })
        .collect();
    first_seen.retain(|key, _| blocked.contains(key) || key.starts_with(GAP));
    let mut stuck: Vec<Stuck> = missions
        .iter()
        .filter_map(|view| judge(view, charge, now, first_seen, live_stations))
        .collect();
    if charge.scope == ChargeScope::M {
        stuck.extend(charges_stuck(state, charge, now, first_seen));
    }
    Survey {
        missions,
        stuck,
        open_reports: unassessed(state, &charge.scope),
        own_notices: own_notices(state, charge),
    }
}

/// The open notices `charge` filed itself in its own scope that it has yet to settle, oldest
/// first; an Operation's charge also has those any Operation's charge filed in the Operations it
/// keeps, so they pass with the Operation. Left out: one tied to a condition AI6 tracks, which
/// closes itself when the condition clears, and one that waits for a person's decision or that the
/// Station closes on its own, so the charge is never woken for what it cannot settle. At most
/// `max_reports_per_turn` are named, as for the Reports it assesses. Blocks.
pub(in crate::station::server) fn own_notices(
    state: &DaemonState,
    charge: &Charge,
) -> Vec<OwnNotice> {
    let who = charge.scope.to_string();
    let open = open_in_area(state, &charge.scope);
    let held: BTreeMap<String, &Report> = open.iter().map(|r| (r.id.clone(), r)).collect();
    let mut notices: Vec<(f64, OwnNotice)> = open
        .iter()
        .filter(|report| {
            let filed = match &report.filer {
                ReportFiler::Charge { scope, .. } if charge.scope.operation().is_some() => {
                    scope.starts_with("operation:")
                }
                ReportFiler::Charge { scope, .. } => *scope == who,
                _ => false,
            };
            filed
                && report.condition.is_none()
                && !super::notice::SETTLED_ELSEWHERE.contains(&report.kind.as_str())
        })
        .map(|report| {
            (
                report.created,
                OwnNotice {
                    id: report.id.clone(),
                    kind: report.kind.clone(),
                    filed_at: report.created,
                    about: None,
                },
            )
        })
        .collect();
    notices.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut listed: Vec<OwnNotice> = notices
        .into_iter()
        .map(|(_, notice)| notice)
        .take(charge.settings.max_reports_per_turn.or_max())
        .collect();
    if !listed.is_empty() {
        let standing = Standing::read(state, unix_now(), charge.settings.max_named_per_report);
        for notice in &mut listed {
            notice.about = held
                .get(&notice.id)
                .and_then(|report| standing.about(report));
        }
    }
    listed
}

/// The open Reports of the scopes that are `charge`'s own: an Operation's charge's, those of the
/// Operations it keeps. Blocks.
fn open_in_area(state: &DaemonState, charge: &ChargeScope) -> Vec<Report> {
    let scopes = match charge {
        ChargeScope::M => vec![ReportScope::M],
        ChargeScope::Operation(own) => kept(&state.current().roster, own)
            .into_iter()
            .map(ReportScope::Operation)
            .collect(),
        ChargeScope::Station(station) => vec![ReportScope::Station(station.clone())],
        ChargeScope::EveryStation => Vec::new(),
    };
    scopes
        .into_iter()
        .flat_map(|scope| {
            let filter = ReportFilter::all()
                .in_scope(scope)
                .in_state(ReportState::Open);
            state.intake.reports(&filter).unwrap_or_default()
        })
        .collect()
}

/// How many Reports wait for the charge `charge` to assess: the open ones of its scope, and for
/// M's charge of the scopes it assesses. A Report a charge filed is a notice that charge settles
/// when it is handled, never a backlog, so it is not counted: the notices of charges cannot
/// grow the count they are reported against.
pub(in crate::station::server) fn unassessed(state: &DaemonState, charge: &ChargeScope) -> usize {
    let reports = match charge {
        ChargeScope::M | ChargeScope::EveryStation => state
            .intake
            .reports(&ReportFilter::all().in_state(ReportState::Open))
            .unwrap_or_default(),
        ChargeScope::Operation(_) | ChargeScope::Station(_) => open_in_area(state, charge),
    };
    reports
        .iter()
        .filter(|report| !matches!(report.filer, ReportFiler::Charge { .. }))
        .filter(|report| {
            *charge != ChargeScope::M
                || report.scope == ReportScope::Global
                || covers(state, charge, &report.scope)
        })
        .count()
}

/// A stuck Mission or charge as the event's detail: the Mission's members only when it is one.
#[derive(Debug, Serialize)]
pub(in crate::station::server) struct StuckDetail {
    condition: &'static str,
    since: f64,
    stuck_for_secs: u64,
    why: String,
    #[serde(flatten)]
    mission: Option<StuckMission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    charge: Option<String>,
}

impl StuckDetail {
    /// The condition AI6 tracks that this is, when it is one: a charge whose lease lapsed or
    /// whose turns fail.
    pub(in crate::station::server) fn tracked(&self) -> Option<ReportCondition> {
        let scope = self.charge.clone()?;
        match self.condition {
            "charge-lapsed" => Some(ReportCondition::ChargeLapsed { scope }),
            "charge-failing" => Some(ReportCondition::ChargeFailed { scope }),
            _ => None,
        }
    }
}

/// Where a stuck Mission stands.
#[derive(Debug, Serialize)]
struct StuckMission {
    mission: String,
    handle: Option<String>,
    operation: Option<String>,
    station: Option<String>,
    agent: Option<String>,
    state: String,
    run: Option<String>,
}

/// A stuck Mission or charge as the event's detail.
pub(in crate::station::server) fn stuck_detail(stuck: &Stuck, now: f64) -> StuckDetail {
    StuckDetail {
        condition: stuck.condition,
        since: stuck.since,
        stuck_for_secs: (now - stuck.since).max(0.0) as u64,
        why: stuck.why.clone(),
        mission: stuck.view.as_ref().map(|view| StuckMission {
            mission: view.mission.clone(),
            handle: view.handle.clone(),
            operation: view.operation.clone(),
            station: view.station.clone(),
            agent: view.agent.clone(),
            state: view.state.clone(),
            run: view.run.clone(),
        }),
        charge: stuck.charge.clone(),
    }
}

/// The open Reports a turn of `charge` is to assess, oldest first and at most
/// `max_reports_per_turn`: M's charge assesses the global scope's, the `m` scope's and those of
/// scopes with no charge, an Operation's its Operation's, a Station's its Station's. Only labels
/// are given; the text is read with `read_report` (a Station's charge reads none: its open
/// Reports are listed by `open_reports`). Blocks.
pub(in crate::station::server) fn report_duty(
    state: &DaemonState,
    charge: &Charge,
) -> Option<ReportDuty> {
    let mut open = match &charge.scope {
        ChargeScope::M => {
            let mut open = open_covered(state, &charge.scope);
            let proposals = ReportFilter::all()
                .in_state(ReportState::Open)
                .in_scope(ReportScope::Global);
            open.extend(state.intake.reports(&proposals).ok()?);
            open
        }
        ChargeScope::Operation(_) => open_in_area(state, &charge.scope),
        ChargeScope::Station(_) => open_covered(state, &charge.scope),
        ChargeScope::EveryStation => return None,
    };
    if open.is_empty() {
        return None;
    }
    open.sort_by(|a, b| a.created.total_cmp(&b.created));
    let total = open.len();
    let bound = charge.settings.max_reports_per_turn.or_max();
    let standing = Standing::read(state, unix_now(), charge.settings.max_named_per_report);
    let oldest: Vec<DutyReport> = open
        .iter()
        .take(bound)
        .map(|report| DutyReport {
            id: report.id.clone(),
            kind: report.kind.clone(),
            severity: report.severity,
            filed_at: report.created,
            operation: match &report.scope {
                ReportScope::Operation(operation) => Some(operation.clone()),
                _ => None,
            },
            about: standing.about(report),
        })
        .collect();
    Some(ReportDuty {
        duty: "assess_reports",
        open: total,
        assess_now: oldest,
        how: "Read each with read_report (open_reports for a Station's or M's) and decide it \
              with assess_report. A routine entry (a log line, a status that needs no one) is \
              closed with no_action; so is a notice you filed once what it told is handled. A \
              Report that names Stations or Missions carries `about`: how they stand now, read \
              when this event was built. Judge by that, never by what you remember or by what \
              the Report says.",
    })
}

/// The open Reports a turn of a charge is to assess.
#[derive(Debug, Serialize)]
pub(in crate::station::server) struct ReportDuty {
    duty: &'static str,
    open: usize,
    assess_now: Vec<DutyReport>,
    how: &'static str,
}

/// One open Report, by its labels.
#[derive(Debug, Serialize)]
struct DutyReport {
    id: String,
    kind: String,
    severity: crate::directorates::registry::logbook::Severity,
    filed_at: f64,
    /// The Operation whose Report it is, when it is one's.
    #[serde(skip_serializing_if = "Option::is_none")]
    operation: Option<String>,
    /// How what it names stands now.
    #[serde(skip_serializing_if = "Option::is_none")]
    about: Option<About>,
}
