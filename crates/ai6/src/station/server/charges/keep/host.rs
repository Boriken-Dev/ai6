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
use crate::station::node::host::{Ask, HostService, Outcome};

use super::AreaDesk;

impl AreaDesk {
    /// The service that asks hosts, judged by the policy in force now.
    fn hosts(&self) -> HostService {
        HostService::new(
            self.state.plugins.host_run(),
            Arc::clone(&self.state.intake),
            self.state.config.effective_policy(),
            self.state.station.limits().node.repair_request_life.0,
        )
        .limited(&self.state.station.limits().node)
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
}
