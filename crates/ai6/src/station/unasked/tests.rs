// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Each stand-in's slots answer as the defaults do; only `has_slot` tells an earlier one apart.

use ai6_api::source::{Source, SourceBatch, SourceFacts, SourcePoll, SourceSlot};
use ai6_api::tracker::{
    IssueSpec, PostedComment, ReplyBatch, ReplyPoll, Tracker, TrackerCapabilities, TrackerIssue,
    TrackerLink, TrackerPost, TrackerSlot, TrackerUpdate,
};
use coqui_acp_provider::AgentSession;
use guatiao::library::{Object, ProviderError};

use super::{asked_for_pulls, clearance_refusal, handler_notices, source_facts, tool_limit};
use crate::directorates::m::policies::{EffectivePolicy, PoliciesRecord, PolicyLayers};
use crate::directorates::q::terminal::AgentTerminal;
use crate::directorates::section_00::agent::{
    AgentHandler, AgentHandlerOffers, AgentHandlerSlot, AgentResume, AgentStart,
};

fn refused() -> ProviderError {
    ProviderError::new(guatiao::Status::GUATIAO_ERR_UNSUPPORTED, "not in this test")
}

/// A handler whose provider has the slots, or was built before them.
struct Handler {
    asked: bool,
}

impl AgentHandler for Handler {
    fn start(
        &self,
        _request: AgentStart,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Err(refused())
    }

    fn resume(
        &self,
        _request: AgentResume,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Err(refused())
    }
}

impl AgentHandlerOffers for Handler {
    fn has_slot(&self, _: AgentHandlerSlot) -> bool {
        self.asked
    }
}

struct Reader {
    asked: bool,
}

impl Source for Reader {
    fn facts(&self) -> Result<SourceFacts, ProviderError> {
        Ok(SourceFacts {
            credential_variables: vec!["TRACKER_TOKEN".to_owned()],
            ..SourceFacts::default()
        })
    }

    fn poll(&self, _request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        Err(refused())
    }

    fn has_slot(&self, slot: SourceSlot) -> bool {
        self.asked || !matches!(slot, SourceSlot::Facts)
    }
}

struct Writer {
    asked: bool,
}

impl Tracker for Writer {
    fn capabilities(&self, _: Option<String>) -> Result<TrackerCapabilities, ProviderError> {
        Err(refused())
    }

    fn issue(&self, _: String) -> Result<TrackerIssue, ProviderError> {
        Err(refused())
    }

    fn replies(&self, _: ReplyPoll) -> Result<ReplyBatch, ProviderError> {
        Err(refused())
    }

    fn post(&self, _: TrackerPost) -> Result<PostedComment, ProviderError> {
        Err(refused())
    }

    fn update(&self, _: TrackerUpdate) -> Result<(), ProviderError> {
        Err(refused())
    }

    fn create(&self, _: IssueSpec) -> Result<TrackerIssue, ProviderError> {
        Err(refused())
    }

    fn link(&self, _: TrackerLink) -> Result<(), ProviderError> {
        Err(refused())
    }

    fn has_slot(&self, slot: TrackerSlot) -> bool {
        self.asked || !matches!(slot, TrackerSlot::PullForBranch)
    }
}

fn profile(using: &str) -> EffectivePolicy {
    PolicyLayers::fresh()
        .unwrap()
        .with_record(PoliciesRecord {
            using: using.to_owned(),
            ..PoliciesRecord::default()
        })
        .unwrap()
        .effective()
        .unwrap()
}

#[test]
fn a_clearance_a_provider_cannot_be_asked_about_is_judged_by_the_profile() {
    let older = Handler { asked: false };
    let refusal = clearance_refusal(&profile("default"), "older", &older, "field")
        .unwrap()
        .expect("refused");
    assert!(refusal.contains("is not known"), "{refusal}");
    assert!(refusal.contains("[older at field]"), "{refusal}");
    let open = clearance_refusal(&profile("open"), "older", &older, "field");
    assert_eq!(open, Ok(None));
    let newer = Handler { asked: true };
    let asked = clearance_refusal(&profile("default"), "newer", &newer, "field");
    assert_eq!(asked, Ok(None));
}

#[test]
fn a_provider_that_cannot_be_asked_is_not_taken_to_be_held_or_unchanged() {
    let older = Handler { asked: false };
    let limit = tool_limit(&older).expect("not known to be held");
    assert!(limit.contains("is not known"), "{limit}");
    let notices = handler_notices(&older).expect_err("not known to be unchanged");
    assert!(notices.contains("is not known"), "{notices}");
    let newer = Handler { asked: true };
    assert_eq!(tool_limit(&newer), None);
    assert!(handler_notices(&newer).unwrap().is_empty());
}

#[test]
fn a_source_or_tracker_that_cannot_be_asked_is_not_asked() {
    assert_eq!(source_facts("older", &Reader { asked: false }), None);
    let facts = source_facts("newer", &Reader { asked: true }).unwrap();
    assert_eq!(facts.credential_variables, ["TRACKER_TOKEN"]);
    assert!(asked_for_pulls("older", Box::new(Writer { asked: false })).is_none());
    assert!(asked_for_pulls("newer", Box::new(Writer { asked: true })).is_some());
}
