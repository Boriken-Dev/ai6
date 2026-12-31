//! `ai6ctl describe KIND ID`: one thing's state, why it is blocked, the revisions it runs under,
//! its lease and last turn, its last start, verdict and delivery, joined from answers the gateway
//! already gives (the Station board, the Mission list and detail, a charge, an Operation's
//! Sleepers). The gateway filters each by the caller's permissions, so a person is told only what
//! they may read; a leg that could not be read is named, never left out silently, and every text
//! shown goes through the credential mask.
//!
//! `-o json` prints the answers themselves, the gateway's own types, and what could not be read.

use ai6::RunWaitKind;
use ai6::wire::sleepers::{SleeperAuthorization, SleeperList, SleeperView};
use ai6::wire::{BoardMission, BoardStation};
use clap::{Args, ValueEnum};
use reqwest::{Client, Method, Url};
use serde::{Deserialize, Serialize};

use crate::events::{Format, masked_json, shown};
use crate::times::when;

/// What `describe` is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Kind {
    Station,
    Operation,
    Sleeper,
    Charge,
    Mission,
    Run,
}

#[derive(Debug, Args)]
pub(crate) struct DescribeArgs {
    /// What to describe.
    #[arg(value_enum)]
    kind: Kind,
    /// Its ID: a Station ID, an Operation ID, a Sleeper name, a charge scope (`m`,
    /// `operation:CODENAME`, `station:ID`), a Mission ID or handle, or a Run ID.
    id: String,
    /// The Operation a Sleeper belongs to.
    #[arg(long)]
    operation: Option<String>,
    /// How to print.
    #[arg(short = 'o', long, value_enum, default_value = "text")]
    output: Format,
}

/// A charge as the gateway answers for it: the fields `describe` reads, as `GET
/// /v1/user/charges/SCOPE` names them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Charge {
    #[serde(default)]
    pub(crate) scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ran_on: Option<ai6::RanOn>,
    #[serde(default)]
    pub(crate) configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) station: Option<String>,
    #[serde(default)]
    pub(crate) held: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) lease_expires: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_wake: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) next_wake: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_turn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_ended: Option<String>,
    #[serde(default)]
    pub(crate) running: bool,
    #[serde(default)]
    pub(crate) missing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) why: Option<String>,
}

/// What the gateway answered, leg by leg. A leg that was not asked or could not be read is
/// `None`, and the second says which could not.
#[derive(Debug, Default, Serialize)]
pub(crate) struct Reads {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stations: Option<Vec<BoardStation>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) missions: Option<Vec<BoardMission>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sleepers: Option<SleeperList>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) charge: Option<Charge>,
    /// Each leg that could not be read, with why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) not_read: Vec<String>,
}

/// One line of the description.
pub(crate) type Line = (&'static str, String);

fn hosting<'a>(stations: &'a [BoardStation], operation: &str) -> Vec<&'a BoardStation> {
    stations
        .iter()
        .filter(|station| station.operations.iter().any(|hosted| hosted == operation))
        .collect()
}

fn station_summary(station: &BoardStation) -> String {
    format!(
        "{} {}/{}{}",
        station.station_id,
        station.running,
        station.capacity,
        if station.healthy { "" } else { " unhealthy" }
    )
}

fn is_queued(mission: &BoardMission) -> bool {
    mission
        .pending
        .as_ref()
        .is_some_and(|pending| pending.state == "queued")
}

fn is_running(mission: &BoardMission) -> bool {
    mission
        .disposition
        .as_ref()
        .is_some_and(|disposition| disposition.state == "claimed")
}

/// The kind of a wait as a person reads it.
fn kind_words(kind: &str) -> &str {
    match kind {
        "needs_person" => "needs a person",
        kind => kind,
    }
}

fn pending_line(mission: &BoardMission, now: f64) -> Option<String> {
    let pending = mission.pending.as_ref()?;
    let kind = kind_words(&pending.kind);
    let mut line = format!("{}: {kind}", mission.handle);
    if let Some(reason) = &pending.reason {
        line.push_str(&format!(": {reason}"));
    }
    if pending.failures > 0 {
        line.push_str(&format!(" ({} failed starts", pending.failures));
        if let Some(at) = pending.retry_at {
            line.push_str(&format!(", next try {}", when(now, at)));
        }
        line.push(')');
    }
    Some(line)
}

fn degraded_lines(station: &BoardStation, lines: &mut Vec<Line>) {
    for degradation in &station.degraded {
        lines.push((
            "BLOCKED",
            format!(
                "Station {} is degraded: {} {}: {}",
                station.station_id, degradation.kind, degradation.subject, degradation.reason
            ),
        ));
    }
}

fn config_lines(station: &BoardStation, lines: &mut Vec<Line>) {
    if let Some(config) = &station.config {
        lines.push((
            "REVISION",
            format!(
                "Station {} runs configuration {}",
                station.station_id,
                config.revision.as_deref().unwrap_or("-")
            ),
        ));
        for refused in &config.refused {
            lines.push((
                "BLOCKED",
                format!(
                    "Station {} refused its newest configuration: {refused}",
                    station.station_id
                ),
            ));
        }
    }
}

/// Why an Operation with Missions waiting starts none, from the Stations that host it and what
/// each Mission waits for.
fn operation(id: &str, now: f64, reads: &Reads, lines: &mut Vec<Line>) {
    let (Some(stations), Some(missions)) = (&reads.stations, &reads.missions) else {
        return;
    };
    let mine: Vec<&BoardMission> = missions
        .iter()
        .filter(|mission| mission.operation_id == id)
        .collect();
    let queued = mine.iter().filter(|mission| is_queued(mission)).count();
    let running = mine.iter().filter(|mission| is_running(mission)).count();
    let hosts = hosting(stations, id);
    // Why its branches cannot be checked, from any Station that hosts it.
    if let Some(note) = hosts
        .iter()
        .find_map(|station| station.repository_notes.get(id))
    {
        lines.push(("REPOSITORY", note.clone()));
    }
    lines.push((
        "STATE",
        match (running, queued) {
            (0, 0) => "idle: nothing is queued or running".to_owned(),
            (0, queued) => format!("starting nothing: {queued} queued, none running"),
            (running, queued) => format!("{running} running, {queued} queued"),
        },
    ));
    lines.push((
        "STATIONS",
        if hosts.is_empty() {
            "none hosts it".to_owned()
        } else {
            hosts
                .iter()
                .map(|station| station_summary(station))
                .collect::<Vec<_>>()
                .join(", ")
        },
    ));
    if queued > 0 && running == 0 {
        let healthy: Vec<&BoardStation> = hosts
            .iter()
            .copied()
            .filter(|station| station.healthy)
            .collect();
        let room: Vec<&BoardStation> = healthy
            .iter()
            .copied()
            .filter(|station| station.running < station.capacity)
            .collect();
        lines.push((
            "BLOCKED",
            if hosts.is_empty() {
                format!("no Station hosts {id}: it is on none's list of Operations")
            } else if healthy.is_empty() {
                format!(
                    "no Station that hosts {id} is healthy: {}",
                    hosts
                        .iter()
                        .map(|station| format!(
                            "{} last seen {}",
                            station.station_id,
                            when(now, station.seen)
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            } else if room.is_empty() {
                format!(
                    "every healthy Station that hosts {id} is full: {}",
                    healthy
                        .iter()
                        .map(|station| station_summary(station))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            } else {
                format!(
                    "the Stations that host {id} are healthy and have room ({}): what holds each \
                     Mission is its own, below",
                    room.iter()
                        .map(|station| station_summary(station))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            },
        ));
    }
    for mission in &mine {
        if let Some(line) = pending_line(mission, now) {
            lines.push(("BLOCKED", format!("Mission {line}")));
        }
    }
    for station in &hosts {
        degraded_lines(station, lines);
        config_lines(station, lines);
    }
}

fn station(id: &str, now: f64, reads: &Reads, lines: &mut Vec<Line>) {
    let Some(stations) = &reads.stations else {
        return;
    };
    let Some(found) = stations.iter().find(|station| station.station_id == id) else {
        lines.push(("STATE", "not on the board you may read".to_owned()));
        return;
    };
    lines.push((
        "STATE",
        format!(
            "{}{}, running {} of {}, seen {}",
            if found.healthy {
                "healthy"
            } else {
                "unhealthy"
            },
            if found.headquarters {
                ", Headquarters"
            } else {
                ""
            },
            found.running,
            found.capacity,
            when(now, found.seen)
        ),
    ));
    lines.push(("OPERATIONS", found.operations.join(", ")));
    if !found.healthy {
        lines.push((
            "BLOCKED",
            format!(
                "its last check-in was {}: nothing is placed on it",
                when(now, found.seen)
            ),
        ));
    }
    degraded_lines(found, lines);
    config_lines(found, lines);
    if let Some(config) = &found.config {
        for restart in &config.needs_restart {
            lines.push((
                "BLOCKED",
                format!("a change waits for a restart: {restart}"),
            ));
        }
    }
    for entry in &found.queue {
        lines.push((
            "START",
            format!(
                "queue: {} {} ({}){}",
                entry.mission_id,
                entry.state,
                entry.operation_id,
                entry
                    .waiting
                    .as_deref()
                    .map(|why| format!(": {why}"))
                    .unwrap_or_default()
            ),
        ));
    }
}

fn mission(id: &str, now: f64, reads: &Reads, lines: &mut Vec<Line>) {
    let Some(missions) = &reads.missions else {
        return;
    };
    let Some(found) = missions
        .iter()
        .find(|mission| mission.mission_id == id || mission.handle == id)
    else {
        lines.push(("STATE", "not among the Missions you may read".to_owned()));
        return;
    };
    mission_lines(found, None, (now, reads.not_read.is_empty()), lines);
}

/// A Mission's lines, for the Run `run` of it when one is asked about.
/// `detailed` when the Mission's detail was read, which alone has a Run's final report.
fn mission_lines(
    found: &BoardMission,
    run: Option<&str>,
    (now, detailed): (f64, bool),
    lines: &mut Vec<Line>,
) {
    let wait = found
        .wait
        .as_ref()
        .filter(|wait| run.is_none_or(|run| wait.run_id == run));
    let state = match (&found.pending, &found.disposition) {
        // The brief stays `claimed` until the check is given, or the limit is over.
        _ if wait.is_some_and(|wait| wait.kind == RunWaitKind::Check) => {
            "ended, waits for a check".to_owned()
        }
        _ if wait.is_some_and(|wait| wait.kind == RunWaitKind::Parked) => "parked".to_owned(),
        (Some(pending), _) => format!("{} ({})", pending.state, kind_words(&pending.kind)),
        (None, Some(disposition)) => format!(
            "{}{}",
            disposition.state,
            disposition
                .outcome
                .as_deref()
                .map(|outcome| format!(", {outcome}"))
                .unwrap_or_default()
        ),
        (None, None) => "no filed brief".to_owned(),
    };
    lines.push(("STATE", format!("{} {state}", found.handle)));
    if let Some(line) = pending_line(found, now) {
        lines.push(("BLOCKED", line));
    }
    if let Some(wait) = wait {
        lines.push(("WAITS", wait.words.clone()));
    }
    if let Some(revision) = found.revision {
        lines.push(("REVISION", format!("Mission at revision {revision}")));
    }
    if let Some(disposition) = &found.disposition {
        if let Some(owner) = &disposition.owner {
            lines.push(("LEASE", format!("held or last held by Station {owner}")));
        }
        if let Some(verdict) = &disposition.verdict {
            lines.push(("VERDICT", ai6_diptel::word_of(verdict).to_string()));
        }
    }
    let mut runs = found.history.iter().filter(|attempt| {
        match run.or(wait.map(|wait| wait.run_id.as_str())) {
            Some(run) => attempt.run_id == run,
            None => true,
        }
    });
    if let Some(attempt) = runs.next_back() {
        lines.push((
            "STATE",
            format!(
                "run {} {} on Station {}{}",
                attempt.run_id,
                crate::run_status(attempt, wait),
                attempt.station,
                attempt
                    .lost
                    .as_deref()
                    .map(|why| format!(", lost: {why}"))
                    .unwrap_or_default()
            ),
        ));
        if let Some(revision) = &attempt.roster_revision {
            lines.push((
                "REVISION",
                format!("run {} started on roster {revision}", attempt.run_id),
            ));
        }
        if let Some(route) = &attempt.route {
            lines.push(("REVISION", format!("run {} route {route}", attempt.run_id)));
        }
        if let Some(input) = &attempt.input {
            lines.push((
                "INPUT",
                format!("run {} was given {}", attempt.run_id, given(input)),
            ));
        }
        if let Some(start) = attempt.starts.last() {
            if let Some(old) = start.workspace.as_ref().and_then(|notes| notes.old_base()) {
                lines.push(("BASE", old));
            }
            lines.push((
                "START",
                format!(
                    "{} by handler {} on Station {}",
                    when(now, start.at),
                    start.handler,
                    start.station
                ),
            ));
        }
        if let Some(verdict) = &attempt.verdict {
            lines.push((
                "VERDICT",
                format!(
                    "{} by {}{}",
                    ai6_diptel::word_of(&verdict.verdict),
                    verdict.by,
                    verdict
                        .note
                        .as_deref()
                        .map(|note| format!(": {note}"))
                        .unwrap_or_default()
                ),
            ));
        }
        match &attempt.final_report {
            Some(report) => lines.extend(report.lines().map(|line| ("REPORT", line.to_owned()))),
            None if detailed && crate::run_ended(attempt, wait) => {
                lines.push(("REPORT", crate::NO_FINAL_REPORT.to_owned()));
            }
            None => {}
        }
        lines.push((
            "DELIVERY",
            if attempt.deliverables.is_empty() {
                "nothing named to deliver".to_owned()
            } else {
                format!(
                    "{}; {} finding(s) from probes{}{}",
                    attempt.deliverables.join(", "),
                    attempt.evidence.len(),
                    if attempt.evidence_flags.is_empty() {
                        String::new()
                    } else {
                        format!(", {} not fresh", attempt.evidence_flags.len())
                    },
                    match attempt
                        .evidence
                        .iter()
                        .filter(|found| found.older_than_input.is_some())
                        .count()
                    {
                        0 => String::new(),
                        older => format!(", {older} older than the input"),
                    }
                )
            },
        ));
    }
}

fn holds_run(mission: &BoardMission, id: &str) -> bool {
    mission.runs.iter().any(|run| run.run_id == id)
        || mission.history.iter().any(|attempt| attempt.run_id == id)
}

/// What a standing order's definition gave a run: its revision and the list its brief carries.
pub(crate) fn given(input: &ai6::RunInput) -> String {
    let definition = format!("definition {}", input.definition);
    let Some(sweep) = &input.sweep else {
        return definition;
    };
    let through = sweep.through.as_ref().map_or_else(String::new, |mark| {
        format!(", through item {} of {}", mark.item, mark.updated)
    });
    format!(
        "{definition}; {} item(s) of {} listed, {} left out{through}",
        sweep.listed, sweep.source, sweep.left_out
    )
}

fn run_of(id: &str, now: f64, reads: &Reads, lines: &mut Vec<Line>) {
    let Some(missions) = &reads.missions else {
        return;
    };
    let found = missions.iter().find(|mission| holds_run(mission, id));
    match found {
        Some(found) => {
            if let Some(live) = found.runs.iter().find(|run| run.run_id == id) {
                lines.push((
                    "STATE",
                    format!(
                        "live as {}{}",
                        live.state.as_deref().unwrap_or("-"),
                        live.station_id
                            .as_deref()
                            .map(|station| format!(" on Station {station}"))
                            .unwrap_or_default()
                    ),
                ));
                if let Some(reason) = &live.reason {
                    lines.push(("BLOCKED", reason.clone()));
                }
            }
            mission_lines(found, Some(id), (now, reads.not_read.is_empty()), lines);
        }
        None => lines.push(("STATE", "not among the Runs you may read".to_owned())),
    }
}

fn sleeper(view: &SleeperView, now: f64, lines: &mut Vec<Line>) {
    lines.push((
        "STATE",
        format!(
            "{}, {}, {}",
            if view.enabled { "enabled" } else { "disabled" },
            match view.authorization {
                SleeperAuthorization::Authorized => "authorized",
                SleeperAuthorization::Changed => "changed since it was authorized",
                SleeperAuthorization::Waiting => "never authorized",
            },
            match view.next_window {
                Some(at) => format!("next window {}", when(now, at as f64)),
                None => "no scheduled window".to_owned(),
            }
        ),
    ));
    if !view.enabled {
        lines.push(("BLOCKED", "an operator disabled it".to_owned()));
    }
    if view.authorization != SleeperAuthorization::Authorized {
        lines.push((
            "BLOCKED",
            "its definition is not authorized: nothing fires".to_owned(),
        ));
    }
    if let Some(why) = &view.not_fired {
        lines.push(("BLOCKED", format!("the latest window has not fired: {why}")));
    }
    if let Some(problem) = &view.pin_problem {
        lines.push((
            "BLOCKED",
            format!("its Agent cannot take its briefs: {problem}"),
        ));
    }
    if let Some(handle) = &view.deleted_mission {
        lines.push((
            "BLOCKED",
            format!("its standing Mission {handle} was deleted: nothing fires until it is renewed"),
        ));
    }
    if view.run_now_waiting {
        lines.push((
            "BLOCKED",
            "a run now waits for the Run in flight".to_owned(),
        ));
    }
    if let Some(source) = &view.sweep {
        lines.push((
            "SWEEPS",
            format!("the items of Source {source} that changed since the last window that settled"),
        ));
    }
    if let Some(last) = &view.last {
        lines.push((
            "START",
            format!(
                "window {} fired {}: Mission {} {}{}",
                last.window,
                last.fired_at
                    .map_or("-".to_owned(), |at| when(now, at as f64)),
                last.handle,
                last.state,
                last.reason
                    .as_deref()
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default()
            ),
        ));
    }
}

fn charge(charge: &Charge, now: f64, lines: &mut Vec<Line>) {
    lines.push((
        "STATE",
        format!(
            "{}{}",
            if charge.running {
                "turn under way"
            } else {
                "between turns"
            },
            charge
                .agent
                .as_deref()
                .map(|agent| format!(", Agent {agent}"))
                .unwrap_or_default()
        ),
    ));
    if charge.missing || !charge.configured {
        lines.push((
            "BLOCKED",
            charge
                .why
                .clone()
                .unwrap_or_else(|| "the roster has no record that keeps it".to_owned()),
        ));
    } else if !charge.held {
        lines.push((
            "BLOCKED",
            charge
                .why
                .clone()
                .unwrap_or_else(|| "no Station holds its lease: nothing runs it".to_owned()),
        ));
    }
    lines.push((
        "LEASE",
        match (&charge.station, charge.lease_expires) {
            (Some(station), Some(at)) if charge.held => {
                format!("held by Station {station} until {}", when(now, at))
            }
            _ => "not held".to_owned(),
        },
    ));
    if let Some(ran_on) = &charge.ran_on {
        lines.push((
            "REVISION",
            format!(
                "last turn ran on roster {} route {}",
                ran_on.revision.as_deref().unwrap_or("-"),
                ran_on.route
            ),
        ));
    }
    if let Some(turn) = &charge.last_turn {
        lines.push((
            "TURN",
            format!(
                "{}{}{}",
                turn,
                charge
                    .last_ended
                    .as_deref()
                    .map(|ended| format!(" [{ended}]"))
                    .unwrap_or_default(),
                charge
                    .last_wake
                    .map(|at| format!(", woke {}", when(now, at)))
                    .unwrap_or_default()
            ),
        ));
    }
    if let Some(at) = charge.next_wake {
        lines.push(("START", format!("next timer wake {}", when(now, at))));
    }
}

/// The description of `id` of `kind` from what was read, as lines `KEY value`. A leg that could
/// not be read is named first, so the rest is not taken for the whole.
pub(crate) fn explain(kind: Kind, id: &str, now: f64, reads: &Reads) -> Vec<Line> {
    let mut lines = Vec::new();
    if !reads.not_read.is_empty() {
        lines.push(("PARTIAL READ", reads.not_read.join("; ")));
    }
    match kind {
        Kind::Operation => operation(id, now, reads, &mut lines),
        Kind::Station => station(id, now, reads, &mut lines),
        Kind::Mission => mission(id, now, reads, &mut lines),
        Kind::Run => run_of(id, now, reads, &mut lines),
        Kind::Sleeper => match reads
            .sleepers
            .as_ref()
            .and_then(|list| list.sleepers.iter().find(|view| view.name == id))
        {
            Some(view) => sleeper(view, now, &mut lines),
            None if reads.sleepers.is_some() => {
                lines.push(("STATE", "no such Sleeper in the Operation".to_owned()));
            }
            None => {}
        },
        Kind::Charge => {
            if let Some(found) = &reads.charge {
                charge(found, now, &mut lines);
            }
        }
    }
    lines
}

pub(crate) fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// Reads what `kind` is described from.
async fn gather(
    client: &Client,
    server: &Url,
    token: &str,
    args: &DescribeArgs,
) -> Result<Reads, String> {
    let mut reads = Reads::default();
    match args.kind {
        Kind::Station => match crate::stations(client, server, token).await {
            Ok(board) => reads.stations = Some(board.stations),
            Err(error) => reads_note(&mut reads.not_read, "stations", error),
        },
        Kind::Operation => {
            match crate::stations(client, server, token).await {
                Ok(board) => reads.stations = Some(board.stations),
                Err(error) => reads_note(&mut reads.not_read, "stations", error),
            }
            match crate::missions(client, server, token, Some((&args.id, false))).await {
                Ok(missions) => reads.missions = Some(missions),
                Err(error) => reads_note(&mut reads.not_read, "missions", error),
            }
        }
        Kind::Mission => match crate::named_missions(client, server, token, &args.id).await {
            Ok(missions) => {
                reads.missions =
                    Some(detailed(client, server, token, missions, &mut reads.not_read).await)
            }
            Err(error) => reads_note(&mut reads.not_read, "missions", error),
        },
        Kind::Run => match crate::missions(client, server, token, None).await {
            Ok(mut missions) => {
                missions.retain(|mission| holds_run(mission, &args.id));
                reads.missions =
                    Some(detailed(client, server, token, missions, &mut reads.not_read).await);
            }
            Err(error) => reads_note(&mut reads.not_read, "missions", error),
        },
        Kind::Sleeper => {
            let operation = args
                .operation
                .as_deref()
                .ok_or_else(|| "a Sleeper belongs to an Operation: pass --operation".to_owned())?;
            let request = crate::operation_request(
                client,
                server,
                token,
                Method::GET,
                &[operation, "sleepers"],
            )?;
            match crate::send::<SleeperList>(request, "mission.read", "Sleeper list").await {
                Ok(list) => reads.sleepers = Some(list),
                Err(error) => reads_note(&mut reads.not_read, "sleepers", error),
            }
        }
        Kind::Charge => match crate::get_charge::<Charge>(client, server, token, &args.id).await {
            Ok(found) => reads.charge = Some(found),
            Err(error) => reads_note(&mut reads.not_read, "charge", error),
        },
    }
    Ok(reads)
}

/// The Missions with their detail (every start, the verdicts), where the list leaves it out.
async fn detailed(
    client: &Client,
    server: &Url,
    token: &str,
    missions: Vec<BoardMission>,
    not_read: &mut Vec<String>,
) -> Vec<BoardMission> {
    let mut out = Vec::new();
    for mission in missions {
        match crate::mission_detail(
            client,
            server,
            token,
            &mission.operation_id,
            &mission.mission_id,
        )
        .await
        {
            Ok(detail) => out.push(detail),
            Err(error) => {
                reads_note(not_read, "mission detail", error);
                out.push(mission);
            }
        }
    }
    out
}

fn reads_note(not_read: &mut Vec<String>, what: &str, error: String) {
    not_read.push(format!("{what}: {error}"));
}

pub(crate) async fn run(
    client: &Client,
    server: &Url,
    token: &str,
    args: DescribeArgs,
) -> Result<(), String> {
    let reads = gather(client, server, token, &args).await?;
    match args.output {
        Format::Json => {
            println!("{}", masked_json(&reads)?);
        }
        Format::Text => {
            for (key, value) in explain(args.kind, &args.id, now(), &reads) {
                println!("{key}\t{}", shown(&value));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use ai6::wire::{BoardDisposition, BoardPending};

    use super::*;

    fn station(
        id: &str,
        healthy: bool,
        running: usize,
        capacity: usize,
        hosts: &[&str],
    ) -> BoardStation {
        serde_json::from_value(serde_json::json!({
            "station_id": id, "healthy": healthy, "headquarters": false, "seen": 1000.0,
            "roles": [], "running": running, "capacity": capacity,
            "operations": hosts,
        }))
        .unwrap()
    }

    fn queued(operation: &str, handle: &str, kind: &str, reason: &str) -> BoardMission {
        BoardMission {
            operation_id: operation.to_owned(),
            mission_id: format!("uid-{handle}"),
            handle: handle.to_owned(),
            runs: Vec::new(),
            brief: None,
            usage: None,
            history: Vec::new(),
            conversation_tokens: None,
            pending: Some(BoardPending {
                state: "queued".to_owned(),
                kind: kind.to_owned(),
                reason: Some(reason.to_owned()),
                failures: 0,
                retry_at: None,
                agent: None,
                station: None,
                name: None,
                at: None,
                placement: false,
            }),
            revision: None,
            disposition: None,
            next_exposure: None,
            wait: None,
        }
    }

    fn said(lines: &[Line]) -> String {
        lines
            .iter()
            .map(|(key, value)| format!("{key}\t{value}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn describe_says_an_operation_with_a_checkout_and_no_address_cannot_have_branches_checked() {
        let mut hosting = station("a", true, 0, 2, &["G"]);
        hosting.repository_notes.insert(
            "G".to_owned(),
            "Operation G has a checkout and no `repository` address; the checkout's origin is \
             https://git.example.invalid/team/g"
                .to_owned(),
        );
        let reads = Reads {
            stations: Some(vec![hosting, station("b", true, 0, 2, &["L"])]),
            missions: Some(Vec::new()),
            ..Reads::default()
        };
        let text = said(&explain(Kind::Operation, "G", 2000.0, &reads));
        assert!(
            text.contains("REPOSITORY") && text.contains("no `repository` address"),
            "{text}"
        );
        assert!(
            text.contains("https://git.example.invalid/team/g"),
            "{text}"
        );
        let other = said(&explain(Kind::Operation, "L", 2000.0, &reads));
        assert!(!other.contains("REPOSITORY"), "{other}");
    }

    /// A Mission that ended says so, and who checks it, though its Run is still leased and its
    /// brief claimed; its Agent's last message, or that there is none, follows.
    #[test]
    fn describe_says_a_mission_ended_who_checks_it_and_its_final_report() {
        let wait: ai6::RunWait = serde_json::from_value(serde_json::json!({
            "run_id": "run-1", "kind": "check", "by": "person", "since": 1_789_999_000,
            "words": "run 1 ended and waits for a check since 1789999000 (Unix seconds) by a person: why",
        }))
        .unwrap();
        let run = |report: Option<&str>| -> ai6::wire::MissionRun {
            serde_json::from_value(serde_json::json!({
                "number": 1, "run_id": "run-1", "station": "a", "status": "active",
                "state": "verifying", "final_report": report,
            }))
            .unwrap()
        };
        let mut ended = queued("G", "G-9", "", "");
        ended.pending = None;
        ended.wait = Some(wait);
        ended.history = vec![run(Some("Did it.\nAll of it."))];
        let mut reads = Reads {
            missions: Some(vec![ended]),
            ..Reads::default()
        };
        let text = said(&explain(Kind::Mission, "G-9", 1_790_000_000.0, &reads));
        assert!(
            text.contains("STATE\tG-9 ended, waits for a check"),
            "{text}"
        );
        assert!(
            text.contains("run run-1 ended, waits for a check"),
            "{text}"
        );
        assert!(text.contains("WAITS\trun 1 ended and waits"), "{text}");
        assert!(
            text.contains("REPORT\tDid it.\nREPORT\tAll of it."),
            "{text}"
        );
        assert!(!text.contains("active"), "{text}");

        reads.missions.as_mut().unwrap()[0].history = vec![run(None)];
        let none = said(&explain(Kind::Mission, "G-9", 1_790_000_000.0, &reads));
        assert!(none.contains("REPORT\tno final report"), "{none}");
        // Without the detail, whether there is one is not known.
        reads.not_read.push("mission detail: HTTP 502".to_owned());
        let unread = said(&explain(Kind::Mission, "G-9", 1_790_000_000.0, &reads));
        assert!(!unread.contains("final report"), "{unread}");
    }

    #[test]
    fn describe_says_when_a_mission_is_tried_again_and_when_it_needs_a_person() {
        let mut waits = queued("G", "G-7", "retrying", "no credential could be leased");
        let pending = waits.pending.as_mut().unwrap();
        (pending.failures, pending.retry_at) = (2, Some(1_790_000_160.0));
        let reads = Reads {
            missions: Some(vec![
                waits,
                queued("G", "G-8", "needs_person", "the harness is missing"),
            ]),
            ..Reads::default()
        };
        let now = 1_790_000_000.0;
        let text = said(&explain(Kind::Mission, "G-7", now, &reads));
        assert!(
            text.contains("in 2 min 40 s)") && !text.contains("1790000160"),
            "{text}"
        );
        let text = said(&explain(Kind::Mission, "G-8", now, &reads));
        assert!(
            text.contains("G-8: needs a person: the harness is missing"),
            "{text}"
        );
    }

    #[test]
    fn describe_says_why_an_operation_with_healthy_stations_starts_nothing() {
        let reads = Reads {
            stations: Some(vec![
                station("a", true, 0, 2, &["G"]),
                station("b", true, 1, 4, &["G", "L"]),
            ]),
            missions: Some(vec![queued(
                "G",
                "G-7",
                "waiting",
                "the Agent's account has no room until 14:00",
            )]),
            ..Reads::default()
        };
        let text = said(&explain(Kind::Operation, "G", 2000.0, &reads));
        assert!(
            text.contains("starting nothing: 1 queued, none running"),
            "{text}"
        );
        // The Stations are not what holds it, and the answer says so, naming them.
        assert!(
            text.contains("are healthy and have room (a 0/2, b 1/4)"),
            "{text}"
        );
        // What does hold it is the Mission's own reason.
        assert!(
            text.contains("Mission G-7: waiting: the Agent's account has no room until 14:00"),
            "{text}"
        );
    }

    #[test]
    fn describe_names_the_station_side_cause_when_there_is_one() {
        let missions = Some(vec![queued(
            "G",
            "G-1",
            "unplaced",
            "no Station has taken it",
        )]);
        let none_host = Reads {
            stations: Some(vec![station("a", true, 0, 2, &["L"])]),
            missions: missions.clone(),
            ..Reads::default()
        };
        assert!(
            said(&explain(Kind::Operation, "G", 2000.0, &none_host)).contains("no Station hosts G")
        );
        let unhealthy = Reads {
            stations: Some(vec![station("a", false, 0, 2, &["G"])]),
            missions: missions.clone(),
            ..Reads::default()
        };
        let text = said(&explain(Kind::Operation, "G", 2000.0, &unhealthy));
        assert!(
            text.contains("no Station that hosts G is healthy: a last seen "),
            "{text}"
        );
        assert!(text.contains(", 16 min 40 s ago"), "{text}");
        let full = Reads {
            stations: Some(vec![station("a", true, 2, 2, &["G"])]),
            missions,
            ..Reads::default()
        };
        assert!(
            said(&explain(Kind::Operation, "G", 2000.0, &full))
                .contains("every healthy Station that hosts G is full: a 2/2")
        );
    }

    #[test]
    fn describe_marks_what_it_could_not_read() {
        let reads = Reads {
            stations: Some(vec![station("a", true, 0, 2, &["G"])]),
            missions: None,
            not_read: vec!["missions: Universal Exports returned HTTP 503".to_owned()],
            ..Reads::default()
        };
        let lines = explain(Kind::Operation, "G", 2000.0, &reads);
        assert_eq!(lines[0].0, "PARTIAL READ", "{lines:?}");
        assert!(
            lines[0]
                .1
                .contains("missions: Universal Exports returned HTTP 503")
        );
        // Nothing is said of the Missions that were not read.
        assert!(!said(&lines).contains("starting nothing"));
        // And the answers that were read are the gateway's, in the JSON.
        let json = serde_json::to_string(&reads).unwrap();
        assert!(
            json.contains("\"stations\"") && json.contains("\"not_read\""),
            "{json}"
        );
        assert!(!json.contains("\"missions\""), "{json}");
    }

    #[test]
    fn a_charge_nobody_holds_says_so_and_a_text_is_masked() {
        let held = Charge {
            scope: "operation:ada".to_owned(),
            configured: true,
            held: false,
            why: Some("pushed with ghp_abcdefghijklmnopqrstuvwxyz0123456789".to_owned()),
            ..Charge::default()
        };
        let lines = explain(
            Kind::Charge,
            "operation:ada",
            10.0,
            &Reads {
                charge: Some(held),
                ..Reads::default()
            },
        );
        let blocked = lines.iter().find(|line| line.0 == "BLOCKED").unwrap();
        assert!(
            blocked.1.contains("ghp_"),
            "the raw line holds it; printing masks it"
        );
        assert!(!shown(&blocked.1).contains("ghp_abcdef"));
        assert!(said(&lines).contains("not held"));
    }

    #[test]
    fn a_mission_that_is_filed_and_running_has_no_blocking_line() {
        let mut running = queued("G", "G-2", "queued", "");
        running.pending = None;
        running.disposition = Some(BoardDisposition {
            state: "claimed".to_owned(),
            outcome: None,
            verdict: None,
            owner: Some("a".to_owned()),
        });
        let lines = explain(
            Kind::Mission,
            "G-2",
            10.0,
            &Reads {
                missions: Some(vec![running]),
                ..Reads::default()
            },
        );
        let text = said(&lines);
        assert!(text.contains("held or last held by Station a"), "{text}");
        assert!(!text.contains("BLOCKED"), "{text}");
    }
}
