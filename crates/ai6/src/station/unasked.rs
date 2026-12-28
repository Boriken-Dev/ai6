// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Asks `has_slot` before a slot whose default body answers like a provider: of a provider built
//! before the slot, the answer is not known, and is never taken for the default.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use ai6_api::source::{Source, SourceFacts, SourceSlot};
use ai6_api::tracker::{Tracker, TrackerSlot};

use crate::directorates::m::policies::EffectivePolicy;
use crate::directorates::section_00::agent::{AgentHandler, AgentHandlerSlot};

const EARLIER: &str = "its provider was built before it could be asked";

/// Logs `line` the first time this process says it: routes are weighed and trackers polled often.
fn warn_once(line: String) {
    static SAID: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let first = SAID
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(line.clone());
    if first {
        tracing::warn!("{line}");
    }
}

/// Why a Run at `clearance` may not start on `handler`, the provider `id`; `None` when it may.
/// Where the handler cannot be asked, `handler.clearance_unknown` of `policy` decides.
pub(crate) fn clearance_refusal(
    policy: &EffectivePolicy,
    id: &str,
    handler: &dyn AgentHandler,
    clearance: &str,
) -> Result<Option<String>, String> {
    if handler.has_slot(AgentHandlerSlot::ClearanceRefusal) {
        return handler
            .clearance_refusal(clearance.to_owned())
            .map(|refusal| {
                refusal.map(|reason| format!("it cannot hold {clearance} clearance: {reason}"))
            })
            .map_err(|error| format!("its handler did not answer: {error}"));
    }
    match policy.judge_unknown_clearance(&format!("{id} at {clearance}")) {
        Err(refused) => Ok(Some(format!(
            "whether it holds {clearance} clearance is not known, since {EARLIER}: {refused}"
        ))),
        Ok(finding) => {
            if let Some(finding) = finding {
                warn_once(finding.line());
            }
            Ok(None)
        }
    }
}

/// Why `handler` is not held to the tools an assistant is given; `None` when it is.
#[cfg(any(feature = "publisher", test))]
pub(crate) fn tool_limit(handler: &dyn AgentHandler) -> Option<String> {
    if !handler.has_slot(AgentHandlerSlot::AssistantToolLimit) {
        return Some(format!(
            "whether its harness is held to an assistant's tools is not known, since {EARLIER}"
        ));
    }
    handler
        .assistant_tool_limit()
        .unwrap_or_else(|error| Some(error.to_string()))
}

/// The settings of `handler` to report, or why they are not known.
pub(crate) fn handler_notices(
    handler: &dyn AgentHandler,
) -> Result<Vec<crate::station::settings_status::SettingsNotice>, String> {
    if !handler.has_slot(AgentHandlerSlot::Weakenings) {
        return Err(format!(
            "which of its settings differ from their defaults is not known, since {EARLIER}"
        ));
    }
    handler.weakenings().map_err(|error| error.to_string())
}

/// `tracker` when it can be asked for the pull request of a branch; else it is said once, under
/// `place`, that none is looked for.
pub(crate) fn asked_for_pulls(place: &str, tracker: Box<dyn Tracker>) -> Option<Box<dyn Tracker>> {
    if tracker.has_slot(TrackerSlot::PullForBranch) {
        return Some(tracker);
    }
    warn_once(format!(
        "{place}: no pull request is looked for, and whether a branch has one is not known, since \
         {EARLIER}"
    ));
    None
}

/// What `source`, of the provider `id`, says of its instance; `None` when it says nothing or
/// cannot be asked.
pub(crate) fn source_facts(id: &str, source: &dyn Source) -> Option<SourceFacts> {
    if !source.has_slot(SourceSlot::Facts) {
        warn_once(format!(
            "Source provider {id:?}: its web page, hosts, intake labels and credential variables \
             are not known, so none of its variables is kept from a Run, since {EARLIER}"
        ));
        return None;
    }
    source.facts().ok()
}

#[cfg(test)]
mod tests;
