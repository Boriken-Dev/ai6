//! M heals a Station that went dark: its status, its log, a restart, and a rollback to the
//! release before when the restart does not bring it back.
//!
//! Every step is an ask of the Station's node as `charge:m`, judged by the repair profile in force
//! and audited first as every host act is; the heal adds `station.heal.begin` and
//! `station.heal.end` around them. A step the profile holds for a person ends the heal there: the
//! request is the way to go on, and the Report says so. The outcome is filed as a Report of M's
//! scope (kind [`KIND`]) tied to the check-in it started from; it closes, as `no_action`, when the
//! Station checks in after that one, whether in this heal or later.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::AreaDesk;
use crate::directorates::m::reports::{LinkFiling, ReportFiling};
use crate::directorates::registry::assessments::{self, Assessment, Context, Verdict};
use crate::directorates::registry::reports::{
    ReportFilter, ReportLinkKind, ReportScope, ReportState,
};
use crate::station::node::host::{Ask, HostReply, HostService, LogRead, Outcome};
use crate::station::node::repair::{HEALTH_POLL, MoveReport, Report as NodeReport};
use crate::station::server::DaemonState;

/// The kind of the Report a heal files.
pub(in crate::station::server) const KIND: &str = super::super::notice::HEAL_KIND;

/// The audit action of a heal beginning.
const BEGIN: &str = "station.heal.begin";

/// The audit action of a heal ending, with how.
const END: &str = "station.heal.end";

/// Where work running on its own thread sends its outcome.
type HealAnswer = Receiver<Result<String, String>>;

/// The heals, and the additions of a Station, that outlasted the call that started them, by the Station of each: the next
/// call for that Station reads its answer instead of starting another.
#[derive(Clone, Default)]
pub(in crate::station::server) struct Heals(Arc<Mutex<HashMap<String, HealAnswer>>>);

impl Heals {
    fn take(&self, station: &str) -> Option<HealAnswer> {
        self.0.lock().ok()?.remove(station)
    }

    fn keep(&self, station: &str, answer: HealAnswer) {
        if let Ok(mut running) = self.0.lock() {
            running.insert(station.to_owned(), answer);
        }
    }

    /// What `work` comes to when it ends within `within`; else `still`, and the work goes on under `key`. Work already
    /// going on under `key` is waited for instead of being started again.
    pub(super) fn answering<S: Serialize>(
        &self,
        key: &str,
        within: Duration,
        work: impl FnOnce() -> Result<String, String> + Send + 'static,
        still: impl FnOnce() -> S,
    ) -> Result<String, String> {
        let answer = self.take(key).unwrap_or_else(|| {
            let (sender, answer) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = sender.send(work());
            });
            answer
        });
        match answer.recv_timeout(within) {
            Ok(outcome) => outcome,
            Err(RecvTimeoutError::Timeout) => {
                self.keep(key, answer);
                Ok(crate::directorates::m::knowledge::fenced(
                    "still_running",
                    &still(),
                ))
            }
            Err(RecvTimeoutError::Disconnected) => Err("it stopped without an outcome".to_owned()),
        }
    }
}

/// The answer of a heal still running when its call had to answer.
#[derive(Debug, Serialize)]
struct StillHealing {
    station: String,
    result: &'static str,
    next: &'static str,
}

/// How a heal came out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
enum Healing {
    /// The Station was checking in already; nothing was done.
    Healthy,
    /// A restart brought it back.
    Restarted,
    /// The restart did not, and a rollback to `release` did.
    RolledBack { release: String },
    /// It is still dark, and `why`.
    Dark { why: String },
}

/// What a heal did, step by step, as the answer and the Report tell it.
#[derive(Debug, Serialize)]
struct Healed {
    station: String,
    #[serde(flatten)]
    result: Healing,
    steps: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<String>,
}

impl AreaDesk {
    /// Heals `station` as M: status, log, restart, and a rollback when the restart does not bring
    /// it back within `[node] health_wait`; files the outcome as a Report. Answers within
    /// `[charges] heal_answer_wait`: a heal still waiting then goes on, and the next call for `station`
    /// reads how it ended.
    pub(in crate::station::server) fn heal_station(
        &self,
        station: &str,
        reason: &str,
    ) -> Result<String, String> {
        let limits = self.state.station.limits();
        let wait = limits.node.health_wait.0;
        let within = limits.charges.heal_answer_wait.0;
        self.heal_answering(station, reason, (wait, HEALTH_POLL), within)
    }

    /// [`heal_station_within`](Self::heal_station_within) on a thread of its own, answered within
    /// `within`: its outcome when it ended by then, else that it goes on. A heal of `station` still
    /// running from an earlier call is waited for again instead of starting a second one.
    pub(in crate::station::server) fn heal_answering(
        &self,
        station: &str,
        reason: &str,
        pace: (Duration, Duration),
        within: Duration,
    ) -> Result<String, String> {
        let work = {
            let desk = self.clone();
            let (station, reason) = (station.to_owned(), reason.to_owned());
            move || desk.heal_station_within(&station, &reason, pace)
        };
        self.heals.answering(station, within, work, || StillHealing {
            station: station.to_owned(),
            result: "healing",
            next: "the heal goes on: call station_heal for this Station again to read how it ended",
        })
    }

    /// [`heal_station`](Self::heal_station) waiting `wait` for a check-in after each step, looking
    /// every `poll`.
    pub(in crate::station::server) fn heal_station_within(
        &self,
        station: &str,
        reason: &str,
        (wait, poll): (Duration, Duration),
    ) -> Result<String, String> {
        if !self.is_m() {
            return Err("only M's charge heals another Station".to_owned());
        }
        self.admit()?;
        if station.is_empty() || station.chars().any(char::is_control) {
            return Err("a Station ID is not empty and has no control characters".to_owned());
        }
        if let Some(stop) =
            crate::station::server::stopped::Stopped::read(&self.state).mark(station)
        {
            return Err(format!(
                "Station {station} is {}: it is not healed until it is on, and nobody is woken \
                 for its silence",
                crate::station::server::stopped::said(stop)
            ));
        }
        let Some(before) = self.last_seen(station)? else {
            return Err(format!(
                "unknown Station {station:?}: board lists the Stations this Registry knows"
            ));
        };
        let reason = if reason.trim().is_empty() {
            "the Station has not checked in"
        } else {
            reason
        };
        self.audit(
            BEGIN,
            None,
            &format!("station={station} last_check_in={before}"),
        )?;
        let mut steps = Vec::new();
        // A Registry that stops answering ends the heal too: its end is audited like any other.
        let result = self
            .heal_steps(station, reason, before, (wait, poll), &mut steps)
            .unwrap_or_else(|why| Healing::Dark { why });
        let ending = match &result {
            Healing::Healthy => "healthy".to_owned(),
            Healing::Restarted => "restarted".to_owned(),
            Healing::RolledBack { release } => format!("rolled_back release={release}"),
            Healing::Dark { why } => format!("dark {why}"),
        };
        self.audit(END, None, &format!("station={station} {ending}"))?;
        let report = if result == Healing::Healthy {
            None
        } else {
            let id = self.file_outcome(station, before, &result, &steps)?;
            // A Station that checks in again closes its own Report, here and on later passes.
            close_healed(&self.state);
            Some(id)
        };
        Ok(crate::directorates::m::knowledge::fenced(
            "station_heal",
            &Healed {
                station: station.to_owned(),
                result,
                steps,
                report,
            },
        ))
    }

    /// The Registry's newest check-in of `station`, as Unix seconds, when it has one.
    pub(super) fn last_seen(&self, station: &str) -> Result<Option<f64>, String> {
        Ok(self
            .state
            .intake
            .stations(Duration::MAX)
            .map_err(|error| error.to_string())?
            .iter()
            .filter(|known| known.station() == station)
            .map(|known| known.seen())
            .fold(None, |newest: Option<f64>, seen| {
                Some(newest.map_or(seen, |held| held.max(seen)))
            }))
    }

    /// Waits up to `wait` for a check-in of `station` after `before`.
    pub(super) fn checks_in_after(
        &self,
        station: &str,
        before: f64,
        (wait, poll): (Duration, Duration),
    ) -> Result<bool, String> {
        let deadline = Instant::now() + wait;
        loop {
            if self.last_seen(station)?.is_some_and(|seen| seen > before) {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(poll.min(deadline.saturating_duration_since(Instant::now())));
        }
    }

    /// One step: asks `station`'s node for `ask`, noting what came of it in `steps`. `Err` is why the
    /// step was not done: the host is not reached, it failed there, or the profile does not take it.
    fn heal_step(
        &self,
        station: &str,
        ask: &Ask,
        reason: &str,
        steps: &mut Vec<String>,
    ) -> Result<HostReply, String> {
        let outcome = self.hosts_ask(station, ask, reason).map_err(|why| {
            steps.push(format!("{}: not done: {why}", ask.verb()));
            format!("{} was not done: {why}", ask.verb())
        })?;
        match outcome {
            Outcome::Ran(reply) => {
                steps.push(format!(
                    "{}: {}",
                    ask.verb(),
                    if reply.ok { "ran" } else { "failed" }
                ));
                if reply.ok {
                    Ok(reply)
                } else {
                    Err(format!(
                        "{} failed on the host: {}",
                        ask.verb(),
                        failure_of(&reply)
                    ))
                }
            }
            Outcome::Waiting { request, rule } => {
                steps.push(format!(
                    "{}: held for a person's decision (request {}): {rule}",
                    ask.verb(),
                    request.id
                ));
                Err(format!(
                    "{} waits for a person's decision (request {})",
                    ask.verb(),
                    request.id
                ))
            }
            Outcome::Refused { reason } => {
                steps.push(format!("{}: refused: {reason}", ask.verb()));
                Err(format!("{} is refused: {reason}", ask.verb()))
            }
        }
    }

    fn hosts_ask(&self, station: &str, ask: &Ask, reason: &str) -> Result<Outcome, String> {
        let hosts: HostService = self.hosts();
        hosts.ask(&self.actor(), station, ask, reason, None)
    }

    fn heal_steps(
        &self,
        station: &str,
        reason: &str,
        before: f64,
        pace: (Duration, Duration),
        steps: &mut Vec<String>,
    ) -> Result<Healing, String> {
        let dark = |why: String| Ok(Healing::Dark { why });
        // Status: a Station running and checking in needs nothing.
        let status = match self.heal_step(station, &Ask::Status, reason, steps) {
            Ok(reply) => reply,
            Err(why) => return dark(why),
        };
        if let Ok(NodeReport::Status(found)) = serde_json::from_str::<NodeReport>(&status.stdout)
            && found.station_active == Some(true)
            && found.last_check_in.is_some()
        {
            steps.push("status: the Station is running and checking in".to_owned());
            return Ok(Healing::Healthy);
        }
        // Log: what it said last, kept short, in the Report.
        let charges = &self.state.station.limits().charges;
        match self.heal_step(
            station,
            &Ask::Logs(LogRead::last(charges.heal_log_lines)),
            reason,
            steps,
        ) {
            Ok(reply) => {
                if let Ok(NodeReport::Logs(logs)) =
                    serde_json::from_str::<NodeReport>(&reply.stdout)
                {
                    let read: Vec<&str> = logs.text.lines().collect();
                    let left = read
                        .len()
                        .saturating_sub(charges.heal_report_lines.or_max());
                    let said = match left {
                        0 => "log, last lines".to_owned(),
                        left => format!("log, last lines ({left} before them left out)"),
                    };
                    steps.push(format!("{said}:\n{}", read[left..].join("\n")));
                }
            }
            Err(why) => steps.push(format!("log not read ({why})")),
        }
        // Restart.
        if let Err(why) = self.heal_step(station, &Ask::Restart, reason, steps) {
            return dark(why);
        }
        if self.checks_in_after(station, before, pace)? {
            steps.push("the Station checked in after the restart".to_owned());
            return Ok(Healing::Restarted);
        }
        steps.push(format!(
            "the Station did not check in within {}s of the restart",
            pace.0.as_secs()
        ));
        // Rollback to the release before.
        let moved = match self.heal_step(station, &Ask::Rollback { release: None }, reason, steps) {
            Ok(reply) => reply,
            Err(why) => return dark(why),
        };
        let moved: Option<MoveReport> = match serde_json::from_str::<NodeReport>(&moved.stdout) {
            Ok(NodeReport::Rollback(moved)) => Some(moved),
            _ => None,
        };
        if self.checks_in_after(station, before, pace)? {
            let release =
                moved.map_or_else(|| "the release before".to_owned(), |moved| moved.release);
            steps.push(format!("the Station checked in on {release}"));
            return Ok(Healing::RolledBack { release });
        }
        dark(match moved.and_then(|moved| moved.reason) {
            Some(why) => format!("the rollback did not bring it back: {why}"),
            None => "it did not check in after the rollback".to_owned(),
        })
    }

    /// Files the Report of a heal, tied to the check-in it started from.
    fn file_outcome(
        &self,
        station: &str,
        before: f64,
        result: &Healing,
        steps: &[String],
    ) -> Result<String, String> {
        let (title, severity) = match result {
            Healing::Healthy => unreachable!("a healthy Station files no Report"),
            Healing::Restarted => (
                format!("Station {station} was dark: restarted, and it checks in again"),
                "info",
            ),
            Healing::RolledBack { release } => (
                format!(
                    "Station {station} was dark: rolled back to {release}, and it checks in again"
                ),
                "warning",
            ),
            Healing::Dark { why } => (
                format!("Station {station} is dark and is not healed: {why}"),
                "critical",
            ),
        };
        let filing = ReportFiling {
            title,
            text: format!(
                "What M did, in order (each is audited as station.host.act):\n{}",
                steps
                    .iter()
                    .map(|step| format!("- {step}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            severity: Some(severity.to_owned()),
            kind: Some(KIND.to_owned()),
            links: vec![LinkFiling {
                kind: "evidence".to_owned(),
                id: format!("dark:{station}:{before}"),
            }],
            ..ReportFiling::default()
        };
        // One Report per dark Station: a heal while an earlier one is open updates it.
        let notice = crate::station::server::charges::notice::Notice {
            filing,
            subject: Some(format!("{KIND}|{}|{station}", ReportScope::M)),
            condition: None,
        };
        Ok(self.place_notice(notice, None)?.id)
    }
}

/// Why a verb failed on the host: the reason a rollback gives, else the first line it printed.
fn failure_of(reply: &HostReply) -> String {
    if let Ok(NodeReport::Rollback(moved) | NodeReport::Install(moved)) =
        serde_json::from_str::<NodeReport>(&reply.stdout)
        && let Some(reason) = moved.reason
    {
        return reason;
    }
    first_line(&reply.stderr, &reply.stdout).to_owned()
}

/// The first line of `stderr`, or of `stdout` when it says nothing.
fn first_line<'a>(stderr: &'a str, stdout: &'a str) -> &'a str {
    [stderr, stdout]
        .into_iter()
        .find_map(|text| text.lines().find(|line| !line.trim().is_empty()))
        .unwrap_or("no output")
}

/// The Station and the check-in a `station-dark` Report was filed from.
fn dark_of(report: &crate::directorates::registry::reports::Report) -> Option<(String, f64)> {
    report
        .links
        .iter()
        .filter(|link| link.kind == ReportLinkKind::Evidence)
        .find_map(|link| {
            let rest = link.id.strip_prefix("dark:")?;
            let (station, seen) = rest.rsplit_once(':')?;
            Some((station.to_owned(), seen.parse().ok()?))
        })
}

/// Closes every open `station-dark` Report of M whose Station has checked in since: assessed
/// `no_action` as `charge:m`, which audits it, with the check-in that settled it as the reason.
/// Blocks on the Registry; what cannot be read or closed stays open for the next pass.
pub(in crate::station::server) fn close_healed(state: &DaemonState) {
    let filter = ReportFilter {
        scope: Some(ReportScope::M),
        state: Some(ReportState::Open),
        kind: Some(KIND.to_owned()),
        ..ReportFilter::default()
    };
    let Ok(open) = state.intake.reports(&filter) else {
        return;
    };
    let Ok(known) = state.intake.stations(Duration::MAX) else {
        return;
    };
    let settings = state
        .config
        .report_settings()
        .unwrap_or_else(|_| state.roster.settings().reports.clone());
    for report in open {
        let Some((station, before)) = dark_of(&report) else {
            continue;
        };
        let Some(seen) = known
            .iter()
            .filter(|known| known.station() == station && known.seen() > before)
            .map(|known| known.seen())
            .reduce(f64::max)
        else {
            continue;
        };
        let reason = format!("Station {station} checked in again, at {seen}");
        let reads = |_: &ReportScope| true;
        let context = Context::within(&settings, &reads);
        let assessment = Assessment::new(
            &report.id,
            Verdict::NoAction,
            &reason,
            "charge:m",
            state.clock.now() as f64,
        );
        if let Err(error) = assessments::assess(state.intake.as_ref(), &assessment, &context) {
            tracing::warn!(%error, report = %report.id, "a healed Station's Report was not closed");
        }
    }
}
