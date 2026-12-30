//! M's way into another Station's host: its status, its log, a command of its own, and the repair
//! verbs of `ai6 theater repair`, each through that Station's node and judged by the profile in
//! force.
//!
//! Only M's charge has these tools; a Station's or an Operation's charge never reaches another
//! Station's host. A verb the profile holds for a person's decision files a request and answers
//! that it waits; when a person decides, M is woken `repair_decided:<id>` and asks again with
//! that ID, which runs the act once for exactly the arguments decided.

use std::sync::Arc;

use crate::directorates::m::knowledge::fenced;
use crate::directorates::m::theaters::LOCAL_THEATER;
use crate::station::node::host::{Ask, HostService, Outcome};
use crate::station::server::head_of_station::{self, HostAct, Judged, Place};

use super::AreaDesk;

impl AreaDesk {
    /// The service that asks hosts, judged by the policy in force now.
    pub(super) fn hosts(&self) -> HostService {
        HostService::new(
            self.state.plugins.host_run(),
            Arc::clone(&self.state.intake),
            self.state.config.effective_policy(),
            self.state.station.limits().node.repair_request_life.0,
        )
        .limited(&self.state.station.limits().node)
        .masking(super::super::masker(&self.state, &self.actor()))
    }

    /// Asks `station`'s host for `ask` as this charge. Blocks.
    ///
    /// A host act is not an act on a Mission: it names no Operation, and only M's charge, which
    /// still holds its lease, may take it.
    pub(in crate::station::server) fn host(
        &self,
        station: &str,
        ask: &Ask,
        reason: &str,
        approved: Option<&str>,
    ) -> Result<String, String> {
        if !self.is_m() {
            return Err("only M's charge reaches another Station's host".to_owned());
        }
        self.admit()?;
        let outcome = self
            .hosts()
            .ask(&self.actor(), station, ask, reason, approved)?;
        let tool = match &outcome {
            Outcome::Ran(_) => "station_host",
            Outcome::Waiting { .. } => "station_repair_waiting",
            Outcome::Refused { .. } => "station_repair_refused",
        };
        Ok(fenced(tool, &outcome))
    }

    /// Acts as M on the host of `station`, or on `theater`, a Theater `station` manages, by the
    /// way [`HostRun::client`](crate::station::node::host::HostRun::client) finds: judged by the
    /// profile's `repair.*` facts, audited first as `charge:m` with `station=` and `theater=`, and
    /// held for a person's decision as every host act is. Blocks.
    ///
    /// A Station this Registry does not know, and a Theater `station`'s configuration does not
    /// declare, answer as unknown and nothing runs.
    pub(in crate::station::server) fn host_act(
        &self,
        (station, theater): (&str, Option<&str>),
        act: &HostAct,
        reason: &str,
        approved: Option<&str>,
    ) -> Result<String, String> {
        if !self.is_m() {
            return Err("only M's charge reaches another Station's host".to_owned());
        }
        self.admit()?;
        if station.is_empty() || station.chars().any(char::is_control) {
            return Err("a Station ID is not empty and has no control characters".to_owned());
        }
        let theater = theater.filter(|id| *id != LOCAL_THEATER);
        if theater.is_some_and(|id| id.is_empty() || id.chars().any(char::is_control)) {
            return Err("a Theater ID is not empty and has no control characters".to_owned());
        }
        let known = station == self.state.station_id
            || self
                .state
                .intake
                .stations(std::time::Duration::MAX)
                .map_err(|error| error.to_string())?
                .iter()
                .any(|known| known.station() == station);
        if !known {
            return Err(format!(
                "unknown Station {station:?}: board lists the Stations this Registry knows"
            ));
        }
        let declared = match theater {
            Some(id) => Some(
                self.state
                    .config
                    .theater_of(station, id)?
                    .ok_or_else(|| format!("unknown Theater {id:?} of Station {station:?}"))?,
            ),
            None => None,
        };
        let client = self
            .state
            .plugins
            .host_run()
            .client(station, declared.as_ref())?;
        let place = Place {
            station,
            theater,
            client: Arc::new(client),
        };
        let acted = head_of_station::perform(
            &self.state,
            &self.terminals,
            (&self.actor(), &place),
            Judged::Repair,
            (act, reason, approved),
        )?;
        Ok(fenced("station_host", &acted))
    }
}
