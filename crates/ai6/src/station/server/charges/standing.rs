//! How what a Report is about stands now, read when an event is built.
//!
//! A charge that is shown a notice it filed, or a Report to assess, judges it from what the event
//! says. The words of a Report are the filer's, written when it was filed; the Stations and
//! Missions they name have moved since. So each Report an event lists comes with the present
//! state of what it names: a Station with its last check-in and whether it is dark now, a Mission
//! with its state. A Report that names none of them carries nothing. What is listed per Report is
//! bounded by the charge's `max_named_per_report`.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

use serde::Serialize;

use super::super::DaemonState;
use super::area::run_view;
use super::notice::names;
use crate::bounds::Limit;
use crate::directorates::registry::reports::{Report, ReportLinkKind};
use crate::directorates::registry::runs::{RunQuery, RunRecord};

/// How the things a Report names stand, as of `as_of`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(in crate::station::server) struct About {
    /// When this was read, as Unix seconds.
    as_of: f64,
    /// The Stations it names, by how they stand now.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stations: Vec<StationNow>,
    /// The Missions it names (or is linked to), by their state now.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    missions: Vec<MissionNow>,
}

/// A Station named by a Report, as it stands now.
#[derive(Debug, Clone, Serialize, PartialEq)]
struct StationNow {
    station: String,
    /// `alive` while it checks in inside the dark window, `dark` once it stopped.
    state: &'static str,
    /// Its last check-in, as Unix seconds.
    last_check_in: f64,
    /// Seconds since that check-in.
    silent_for_secs: u64,
}

/// A Mission named by a Report, as it stands now.
#[derive(Debug, Clone, Serialize, PartialEq)]
struct MissionNow {
    mission: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    handle: Option<String>,
    /// Its state by its latest Run: `working`, `blocked`, `verifying`, `done`, and the rest.
    state: String,
}

impl About {
    /// Whether it names nothing, so the event carries no `about` for the Report.
    fn is_empty(&self) -> bool {
        self.stations.is_empty() && self.missions.is_empty()
    }

    /// What it says apart from its times, which change at every read: to tell that what a
    /// Report is about changed.
    pub(in crate::station::server) fn state_hash(&self, into: &mut impl Hasher) {
        for station in &self.stations {
            (&station.station, station.state).hash(into);
        }
        for mission in &self.missions {
            (&mission.mission, &mission.state).hash(into);
        }
    }
}

/// One read of the Registry for the Stations and Missions, to answer for any number of Reports.
pub(in crate::station::server) struct Standing {
    now: f64,
    /// Every known Station with its last check-in and whether it is alive.
    stations: Vec<(String, f64, bool)>,
    /// Each Mission's state by its latest Run, with its handle.
    missions: BTreeMap<String, (Option<String>, String)>,
    bound: Limit,
}

impl Standing {
    /// Reads the Stations and the Runs now; unreadable ones leave the Report's `about` out rather
    /// than guessing. Blocks.
    pub(in crate::station::server) fn read(state: &DaemonState, now: f64, bound: Limit) -> Self {
        let dark_window = state.station.limits().head_of_station.dark_window.0;
        let alive_within = state.intake.limits().stations.gone_dark_after.0;
        let alive: Vec<String> = state
            .intake
            .stations(alive_within)
            .map(|records| {
                records
                    .iter()
                    .map(|record| record.station().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let stations = state
            .intake
            .stations(dark_window.max(alive_within))
            .map(|records| {
                records
                    .iter()
                    .map(|record| {
                        (
                            record.station().to_owned(),
                            record.seen(),
                            alive.iter().any(|name| name == record.station()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut latest: BTreeMap<String, RunRecord> = BTreeMap::new();
        let asked = RunQuery::new().latest();
        for record in state.intake.find_runs(&asked).unwrap_or_default() {
            match latest.get(&record.mission_id) {
                Some(held) if held.number >= record.number => {}
                _ => {
                    latest.insert(record.mission_id.clone(), record);
                }
            }
        }
        let missions = latest
            .into_iter()
            .map(|(mission, run)| {
                let view = run_view(&run, false, now);
                let handle = view.as_ref().and_then(|view| view.handle.clone());
                let word = view.map_or_else(
                    || {
                        run.result
                            .as_ref()
                            .map_or_else(|| "over".to_owned(), |result| result.state.to_string())
                    },
                    |view| view.state,
                );
                (mission, (handle, word))
            })
            .collect();
        Self {
            now,
            stations,
            missions,
            bound,
        }
    }

    /// How what `report` names stands, or nothing when it names no Station or Mission we know.
    /// At most the setting's number of each are given, those named first.
    pub(in crate::station::server) fn about(&self, report: &Report) -> Option<About> {
        let words = [report.title.as_str(), report.text.as_str()];
        let said = |entity: &str| words.iter().any(|text| names(text, entity));
        let room = self.bound.or_max();
        let stations: Vec<StationNow> = self
            .stations
            .iter()
            .filter(|(station, _, _)| said(station))
            .take(room)
            .map(|(station, seen, alive)| StationNow {
                station: station.clone(),
                state: if *alive { "alive" } else { "dark" },
                last_check_in: *seen,
                silent_for_secs: (self.now - seen).max(0.0) as u64,
            })
            .collect();
        let linked = |mission: &str| {
            report
                .links
                .iter()
                .any(|link| link.kind == ReportLinkKind::Mission && link.id == mission)
        };
        let missions: Vec<MissionNow> = self
            .missions
            .iter()
            .filter(|(mission, (handle, _))| {
                linked(mission) || said(mission) || handle.as_deref().is_some_and(said)
            })
            .take(room)
            .map(|(mission, (handle, state))| MissionNow {
                mission: mission.clone(),
                handle: handle.clone(),
                state: state.clone(),
            })
            .collect();
        let about = About {
            as_of: self.now,
            stations,
            missions,
        };
        (!about.is_empty()).then_some(about)
    }
}
