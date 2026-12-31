// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a charge looks at to find why something fails: a Station's log, and one answer with its
//! configuration check, libraries, health and build.
//!
//! M looks at any Station and a Station's charge at its own. The Station the charge runs on is read
//! here, through this host's service manager; another through its node, as every ask of its host is.
//! Reading a log is an act on a host: the profile in force judges it (M's as the repair verb `logs`,
//! a Station's charge's as the host verb `read`) and its record is written first.

use std::sync::Arc;

use serde::Serialize;

use super::AreaDesk;
use crate::directorates::m::knowledge::fenced;
use crate::directorates::m::placement::Degradation;
use crate::directorates::m::theaters::LOCAL_THEATER;
use crate::station::built::Built;
use crate::station::config_check;
use crate::station::node::act::{self, Act};
use crate::station::node::host::{Ask, LogRead, Outcome, RegistrySink};
use crate::station::node::repair;
use crate::station::server::{health, unix_now};
use crate::wire::SourcePollLiveness;

/// What a configuration check found.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Configuration {
    /// This Station's, judged here as a start on it would.
    Checked {
        /// A Station would not start on it as it is.
        refused: bool,
        lines: Vec<String>,
    },
    /// `ai6 config check` on another Station's host.
    Asked(Outcome),
    /// Why it was not checked.
    NotChecked(String),
}

/// The provider libraries a Station loaded and the ones it did not, with why.
#[derive(Debug, Serialize)]
struct Libraries {
    /// The providers that loaded: ID, version and the kinds each serves.
    providers: Vec<String>,
    /// Libraries that are not loaded, each with why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_loaded: Vec<String>,
}

/// The answer of `station_check`.
#[derive(Debug, Serialize)]
struct Checked {
    station: String,
    /// When the Station was read or last checked in, as Unix seconds.
    seen: f64,
    /// The build it runs; absent when its check-ins name none.
    #[serde(skip_serializing_if = "Option::is_none")]
    built: Option<Built>,
    configuration: Configuration,
    libraries: Libraries,
    /// What keeps the Station from being whole, each with its reason.
    health: Vec<Degradation>,
    /// Each Source it polls: when it last succeeded, and the step and error of a failure.
    sources: Vec<SourcePollLiveness>,
}

/// A provider as the answer lists it.
fn listed(providers: &[crate::providers::ProviderEntry]) -> Vec<String> {
    providers
        .iter()
        .map(|entry| {
            format!(
                "{} {} ({})",
                entry.id,
                entry.version,
                entry.kinds.join(", ")
            )
        })
        .collect()
}

impl AreaDesk {
    /// `station`, or this one when it names none; refused when it is another's and the charge is not M's.
    fn looked_at(&self, station: Option<&str>) -> Result<String, String> {
        self.admit()?;
        let own = &self.state.station_id;
        match station.filter(|id| !id.is_empty()) {
            Some(id) if id != own && !self.is_m() => Err(format!(
                "you look at your own Station, {own:?}; only M's charge looks at another"
            )),
            Some(id) => Ok(id.to_owned()),
            None => Ok(own.clone()),
        }
    }

    /// The lines of `station`'s log that `read` asks for. Blocks.
    pub(in crate::station::server) fn station_logs(
        &self,
        station: Option<&str>,
        read: LogRead,
        reason: &str,
        approved: Option<&str>,
    ) -> Result<String, String> {
        let station = self.looked_at(station)?;
        let ask = Ask::Logs(read.clone());
        if station != self.state.station_id {
            return self.host(&station, &ask, reason, approved);
        }
        ask.check()?;
        let policy = self.state.config.effective_policy();
        let (way, verb) = if self.is_m() {
            (policy.judge_station_repair("logs")?, "logs")
        } else {
            (policy.judge_station_host("read")?, "read")
        };
        let service = self.hosts();
        let mut args = vec![format!("target={LOCAL_THEATER}"), "log".to_owned()];
        args.extend(read.args());
        let actor = self.actor();
        if let Some(held) = service.gate(
            way,
            (&actor, &station),
            (verb, &args),
            reason,
            approved,
            None,
        )? {
            return Ok(fenced("station_host", &held));
        }
        let limits = &self.state.station.limits().node;
        let words = service.masked_words(&read.args());
        let sink = RegistrySink(Arc::clone(&self.state.intake));
        let record =
            Act::new(&actor, &station, "logs", &words).limit(limits.command_audit_bytes as usize);
        let control = self.state.plugins.host_run().own_service(limits);
        let found = act::audited(&sink, &record, || {
            repair::read_log(control.as_ref(), limits, &read).map_err(|error| error.to_string())
        })
        .map_err(|error| error.to_string())?;
        Ok(fenced("station_host", &found))
    }

    /// What `station` runs with and how it is. Blocks.
    pub(in crate::station::server) fn station_check(
        &self,
        station: Option<&str>,
    ) -> Result<String, String> {
        let station = self.looked_at(station)?;
        let checked = if station == self.state.station_id {
            self.check_here(station)
        } else {
            self.check_there(station)?
        };
        Ok(fenced("station_check", &checked))
    }

    /// This Station, read here.
    fn check_here(&self, station: String) -> Checked {
        let state = &self.state;
        let scan = state.plugins.scan_summary();
        let not_loaded = scan
            .failed
            .iter()
            .chain(&scan.refused)
            .chain(&scan.unreadable)
            .cloned()
            .collect();
        Checked {
            seen: unix_now(),
            built: Some(Built::here()),
            configuration: self.configuration(&station),
            libraries: Libraries {
                providers: listed(&state.plugins.catalog()),
                not_loaded,
            },
            health: health::degradations(state),
            sources: health::source_polls(state),
            station,
        }
    }

    /// The configuration stored now, judged as this Station would start on it.
    fn configuration(&self, station: &str) -> Configuration {
        let Some(bootstrap) = &self.state.station.bootstrap else {
            return Configuration::NotChecked(
                "this Station was started without a bootstrap file".to_owned(),
            );
        };
        let Some(provider) = self.state.config.provider() else {
            return Configuration::NotChecked(
                "this Station was started with a configuration that is not stored".to_owned(),
            );
        };
        match provider.load_degraded(station) {
            Err(error) => Configuration::NotChecked(format!("it does not load: {error}")),
            Ok(snapshot) => {
                let mut check = config_check::check_station(bootstrap, &snapshot, station);
                check
                    .errors
                    .extend(config_check::inline_secrets(provider.as_ref(), station));
                Configuration::Checked {
                    refused: check.refused(),
                    lines: check.lines(),
                }
            }
        }
    }

    /// Another Station: what its last check-in said, and its host's own configuration check.
    fn check_there(&self, station: String) -> Result<Checked, String> {
        let record = self
            .state
            .intake
            .stations(std::time::Duration::MAX)
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|known| known.station() == station)
            .ok_or_else(|| {
                format!("unknown Station {station:?}: board lists the Stations this Registry knows")
            })?;
        let asked = self
            .hosts()
            .ask(&self.actor(), &station, &Ask::ConfigCheck, "", None);
        let seen = record.seen();
        let check_in = record.into_check_in();
        Ok(Checked {
            station,
            seen,
            built: check_in.build.as_deref().map(Built::of),
            configuration: asked.map_or_else(Configuration::NotChecked, Configuration::Asked),
            libraries: Libraries {
                providers: listed(&check_in.providers),
                not_loaded: check_in
                    .found_libraries
                    .iter()
                    .map(|found| format!("{}: {}", found.file, found.verdict))
                    .collect(),
            },
            health: check_in.degraded,
            sources: check_in.source_polls.unwrap_or_default(),
        })
    }
}
