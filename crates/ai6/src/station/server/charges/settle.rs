//! Every scope has an assessor, so what a charge reports can be settled.
//!
//! An Operation's charge assesses its Operation's Reports. Two scopes had no one but a person:
//! `m` and `station:ID`, so every notice a charge filed there waited for a person. Now M's charge
//! assesses the `m` scope and any scope whose own charge the roster does not hold (an Operation
//! or a Station with none), and a Station's charge assesses its own `station:ID` scope. Each
//! assessment goes through the same assessing the Operation's charge uses: audited first, with
//! the charge as the actor, kept with its reason, and `no_action` closes the Report with a
//! resolution. A Report outside what the charge covers answers as one that does not exist.

use super::super::DaemonState;
use super::super::reports::{AssessCall, ReportDesk};
use crate::directorates::m::approvals::DEFAULT_REQUEST_TTL;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::registry::reports::ReportScope;

pub(in crate::station::server) use super::area::{covers, open_covered};

#[cfg(test)]
#[path = "settle_tests.rs"]
mod tests;

/// Assesses the Report `call` names as the charge `charge` kept by `agent`. Blocks.
pub(in crate::station::server) fn assess(
    state: &DaemonState,
    charge: &ChargeScope,
    agent: &str,
    call: &AssessCall,
) -> Result<String, String> {
    let by = format!("charge:{charge}");
    let covers = |scope: &ReportScope| covers(state, charge, scope);
    ReportDesk::new(state.clone()).assess_covered(call, &by, agent, DEFAULT_REQUEST_TTL, &covers)
}
