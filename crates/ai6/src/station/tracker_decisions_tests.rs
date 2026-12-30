//! Green ink decided by a comment on a linked item, against a Tracker that says what it is told.

use std::fs;
use std::sync::{Arc, Mutex};

use guatiao::library::ProviderError;

use super::issues::poll_replies;
use crate::directorates::m::approvals::ActionScope;
use crate::directorates::m::identity::{MissionId, RunId};
use crate::directorates::m::roster::Roster;
use crate::directorates::registry::approvals::{ApprovalRequest, ApprovalStatus, Decision};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::limits::ApprovalLimits;
use crate::directorates::registry::mission_issues::ReplyState;
use crate::directorates::registry::store::FileRegistry;
use crate::{
    IssueSpec, PostedComment, Reply, ReplyBatch, ReplyPoll, Tracker, TrackerCapabilities,
    TrackerIssue, TrackerLink, TrackerPost, TrackerUpdate,
};

/// A tracker whose comments are whatever the test put there.
#[derive(Clone, Default)]
struct Said(Arc<Mutex<Vec<Reply>>>);

impl Tracker for Said {
    fn capabilities(&self, _: Option<String>) -> Result<TrackerCapabilities, ProviderError> {
        Ok(TrackerCapabilities::default())
    }
    fn issue(&self, item: String) -> Result<TrackerIssue, ProviderError> {
        Ok(TrackerIssue {
            id: item,
            ..TrackerIssue::default()
        })
    }
    fn replies(&self, _: ReplyPoll) -> Result<ReplyBatch, ProviderError> {
        Ok(ReplyBatch {
            replies: self.0.lock().unwrap().clone(),
            cursor: None,
        })
    }
    fn post(&self, _: TrackerPost) -> Result<PostedComment, ProviderError> {
        unreachable!("a decision posts nothing")
    }
    fn update(&self, _: TrackerUpdate) -> Result<(), ProviderError> {
        unreachable!("a decision updates nothing")
    }
    fn create(&self, _: IssueSpec) -> Result<TrackerIssue, ProviderError> {
        unreachable!("a decision creates nothing")
    }
    fn link(&self, _: TrackerLink) -> Result<(), ProviderError> {
        unreachable!("a decision links nothing")
    }
}

struct World {
    _roster_dir: tempfile::TempDir,
    _state_dir: tempfile::TempDir,
    roster: Roster,
    registry: FileRegistry,
    said: Said,
}

impl World {
    /// Operation G with the Source `gh`, whose `decisions` table is `decisions`, and Mission
    /// `m1` linked to `o/r#1`.
    fn new(decisions: &str) -> Self {
        let roster_dir = tempfile::tempdir().unwrap();
        fs::write(
            roster_dir.path().join("operations.toml"),
            format!(
                "[operation.G]\nclearance = \"field\"\ncover = \"overt\"\n\
                 [operation.G.sources.gh]\nprovider = \"github\"\nrepo = \"o/r\"\n\
                 token_env = \"AI6_TEST_NONE\"\n{decisions}\n"
            ),
        )
        .unwrap();
        let roster = Roster::read_dir(roster_dir.path()).unwrap();
        let state_dir = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(state_dir.path());
        registry.elect("station-a", crate::DEFAULT_LEASE).unwrap();
        registry
            .link_issue(&crate::station::sources::source_link(
                "G", "m1", "gh", "o/r#1", None, 1.0,
            ))
            .unwrap();
        Self {
            _roster_dir: roster_dir,
            _state_dir: state_dir,
            roster,
            registry,
            said: Said::default(),
        }
    }

    /// Green ink the Mission's Agent waits for.
    fn ask(&self, kind: &str, target: &str) -> String {
        // Long enough ago for a comment made now to be past the tracker's clock skew.
        self.ask_at(kind, target, unix_now() - 120.0)
    }

    /// As [`ask`](Self::ask), asked at `now`.
    fn ask_at(&self, kind: &str, target: &str, now: f64) -> String {
        let request = ApprovalRequest::try_new(
            "G",
            MissionId::try_new("m1").unwrap(),
            RunId::try_new("run-1").unwrap(),
            "007",
            ActionScope::try_new(kind, target).unwrap(),
            "the release is ready",
            target,
            &ApprovalLimits::default(),
        )
        .unwrap()
        .expiring(now, std::time::Duration::from_secs(3_600));
        self.registry.request_approval(&request).unwrap();
        request.id
    }

    fn comment(&self, id: &str, author: &str, body: &str) {
        self.comment_at(id, author, body, unix_now());
    }

    /// A comment made at `at`, as Unix seconds.
    fn comment_at(&self, id: &str, author: &str, body: &str, at: f64) {
        let made = time::OffsetDateTime::from_unix_timestamp_nanos((at * 1e9) as i128).unwrap();
        self.said.0.lock().unwrap().push(Reply {
            id: id.to_owned(),
            item: "o/r#1".to_owned(),
            author_id: author.to_owned(),
            author: author.to_owned(),
            permitted: true,
            own: false,
            body: body.to_owned(),
            created: made
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap(),
        });
    }

    /// The Agent asks again after a person sent the request back: revision 2, asked at `at`.
    fn revise(&self, id: &str, target: &str, sent_back: f64, at: f64) {
        self.registry
            .amend_approval(
                "G",
                id,
                &crate::Amendment::Rework {
                    by: "ana".to_owned(),
                    revision: 1,
                    note: "change it".to_owned(),
                    at: sent_back,
                },
                sent_back,
            )
            .unwrap();
        self.registry
            .amend_approval(
                "G",
                id,
                &crate::Amendment::Revise(crate::Revising::new(
                    RunId::try_new("run-1").unwrap(),
                    "the release is ready",
                    target,
                    Vec::new(),
                    at,
                    at + 3_600.0,
                )),
                at,
            )
            .unwrap();
    }

    /// The comment `id` as its author edited it afterwards: its creation time stays, its text is new.
    fn edit(&self, id: &str, body: &str) {
        let mut said = self.said.0.lock().unwrap();
        let reply = said.iter_mut().find(|reply| reply.id == id).unwrap();
        body.clone_into(&mut reply.body);
    }

    fn poll(&self) {
        let said = self.said.clone();
        let build =
            move |_: &str,
                  _: &crate::station::sources::SourceSettings|
                  -> Result<Box<dyn Tracker>, String> { Ok(Box::new(said.clone())) };
        poll_replies(
            &self.registry,
            &self.roster,
            &build,
            "station-a",
            unix_now(),
        );
    }

    fn status(&self, id: &str) -> ApprovalStatus {
        self.registry
            .approval("G", id, unix_now())
            .unwrap()
            .expect("the request exists")
    }

    fn audited(&self, action: &str) -> Vec<crate::AuditRecord> {
        self.registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == action)
            .collect()
    }
}

const LISTED: &str = "decisions = { approvers = [\"alice-id\"] }";

fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

#[test]
fn an_approve_from_a_listed_approver_decides_and_is_audited_with_the_comment() {
    let world = World::new(LISTED);
    let id = world.ask("merge", "PR 43");
    world.comment("c-1", "alice-id", "/approve");
    world.poll();

    let ApprovalStatus::Decided(approval) = world.status(&id) else {
        panic!("the request is still pending");
    };
    assert_eq!(approval.decision, Decision::Approved);
    assert_eq!(approval.signer, "tracker:gh:alice-id");
    let audited = world.audited("green_ink.approved");
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(audited[0].actor, "tracker:gh:alice-id");
    assert_eq!(audited[0].operation, "G");
    assert!(audited[0].target.contains(&id), "{}", audited[0].target);
    assert!(
        audited[0].target.contains("comment c-1"),
        "{}",
        audited[0].target
    );
    // The command is not a message for the Agent, and polling again decides nothing twice.
    let stored = world.registry.issue_replies("m1").unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].state, ReplyState::Withheld);
    assert!(stored[0].body.is_empty());
    world.poll();
    assert_eq!(world.audited("green_ink.approved").len(), 1);
}

#[test]
fn a_reject_with_a_reason_refuses_and_carries_the_reason() {
    let world = World::new(LISTED);
    let id = world.ask("push", "main");
    world.comment("c-1", "alice-id", "/reject the tests are red");
    world.poll();
    let ApprovalStatus::Decided(approval) = world.status(&id) else {
        panic!("the request is still pending");
    };
    assert_eq!(approval.decision, Decision::Rejected);
    assert_eq!(approval.note.as_deref(), Some("the tests are red"));
    assert_eq!(world.audited("green_ink.rejected").len(), 1);
}

#[test]
fn a_command_from_anyone_else_decides_nothing_and_is_audited_as_refused() {
    let world = World::new(LISTED);
    let id = world.ask("merge", "PR 43");
    world.comment("c-1", "mallory-id", "/approve");
    world.comment("c-2", "mallory-id", "/reject nope");
    world.poll();
    assert!(matches!(world.status(&id), ApprovalStatus::Pending(_)));
    assert!(world.audited("green_ink.approved").is_empty());
    assert!(world.audited("green_ink.rejected").is_empty());
    let refused = world.audited("green_ink.refused");
    assert_eq!(refused.len(), 2, "{refused:?}");
    assert!(
        refused
            .iter()
            .all(|record| record.actor == "tracker:gh:mallory-id")
    );
    assert!(refused[0].target.contains("not a listed approver"));
    // Nor is the text handed to the Agent.
    assert!(
        world
            .registry
            .issue_replies("m1")
            .unwrap()
            .iter()
            .all(|reply| reply.state == ReplyState::Withheld && reply.body.is_empty())
    );
}

#[test]
fn nothing_is_decided_when_the_request_is_ambiguous_a_promotion_or_absent() {
    let world = World::new(LISTED);
    // Nothing waiting.
    world.comment("c-0", "alice-id", "/approve");
    world.poll();
    assert_eq!(world.audited("green_ink.refused").len(), 1);

    let first = world.ask("merge", "PR 1");
    let second = world.ask("merge", "PR 2");
    world.comment("c-1", "alice-id", "/approve");
    world.poll();
    for id in [&first, &second] {
        assert!(matches!(world.status(id), ApprovalStatus::Pending(_)));
    }
    assert!(
        world
            .audited("green_ink.refused")
            .iter()
            .any(|record| record.target.contains("more than one"))
    );

    let world = World::new(LISTED);
    let promotion = world.ask("clearance", "007 desk");
    world.comment("c-1", "alice-id", "/approve");
    world.poll();
    assert!(matches!(
        world.status(&promotion),
        ApprovalStatus::Pending(_)
    ));
    assert!(
        world.audited("green_ink.refused")[0]
            .target
            .contains("agent.configure")
    );
}

#[test]
fn with_no_approvers_listed_a_command_is_an_ordinary_comment() {
    let world = World::new("");
    let id = world.ask("merge", "PR 43");
    world.comment("c-1", "alice-id", "/approve");
    world.poll();
    assert!(matches!(world.status(&id), ApprovalStatus::Pending(_)));
    assert!(world.audited("green_ink.refused").is_empty());
    let stored = world.registry.issue_replies("m1").unwrap();
    assert_eq!(stored[0].state, ReplyState::Pending);
    assert_eq!(stored[0].body, "/approve");
}

#[test]
fn listing_approvers_is_outside_default_policy() {
    let world = World::new(LISTED);
    let facts = crate::directorates::m::policies::facts::StationFacts::of(
        &world.roster,
        None,
        None,
        None,
        false,
    );
    assert_eq!(facts.operations.sources_decisions, ["G.gh"]);
    let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
        .judge_facts(&facts)
        .unwrap();
    assert!(
        findings
            .found
            .iter()
            .any(|f| f.key == "operations.sources_decisions"),
        "{:?}",
        findings.places()
    );
    let default_facts = crate::directorates::m::policies::facts::StationFacts::of(
        &World::new("").roster,
        None,
        None,
        None,
        false,
    );
    assert!(default_facts.operations.sources_decisions.is_empty());
}

#[test]
fn a_comment_decides_the_revision_that_was_asked_when_it_was_made() {
    let world = World::new(LISTED);
    let now = unix_now();
    let id = world.ask_at("merge", "PR 42", now - 100.0);
    world.revise(&id, "PR 43", now - 60.0, now - 50.0);
    // Read revision 1 (PR 42) at -80: the Agent has asked again since, so nothing is decided.
    world.comment_at("c-1", "alice-id", "/approve", now - 80.0);
    world.poll();
    let ApprovalStatus::Pending(waiting) = world.status(&id) else {
        panic!("a comment on a revision that was changed decides nothing");
    };
    assert_eq!(
        (waiting.revision, waiting.scope.target.as_str()),
        (2, "PR 43")
    );
    assert!(world.audited("green_ink.approved").is_empty());
    let refused = world.audited("green_ink.refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].target.contains("revision 2 waits now"),
        "{}",
        refused[0].target
    );
    // A comment before the request was asked read nothing of it.
    world.comment_at("c-0", "alice-id", "/reject too early", now - 200.0);
    world.poll();
    assert!(matches!(world.status(&id), ApprovalStatus::Pending(_)));
    assert!(world.audited("green_ink.rejected").is_empty());
    // One made after the Agent asked again decides revision 2, and the record says so.
    world.comment_at("c-2", "alice-id", "/approve", now - 10.0);
    world.poll();
    let ApprovalStatus::Decided(approval) = world.status(&id) else {
        panic!("revision 2 was approved");
    };
    assert_eq!(approval.request.revision, 2);
    assert_eq!(approval.decision, Decision::Approved);
}

#[test]
fn a_comment_on_a_request_sent_back_to_its_agent_decides_nothing() {
    let world = World::new(LISTED);
    let now = unix_now();
    let id = world.ask_at("merge", "PR 42", now - 100.0);
    world
        .registry
        .amend_approval(
            "G",
            &id,
            &crate::Amendment::Rework {
                by: "ana".to_owned(),
                revision: 1,
                note: "change it".to_owned(),
                at: now - 50.0,
            },
            now - 50.0,
        )
        .unwrap();
    world.comment_at("c-1", "alice-id", "/approve", now - 10.0);
    world.poll();
    assert!(matches!(world.status(&id), ApprovalStatus::Pending(_)));
    assert!(world.audited("green_ink.approved").is_empty());
    assert!(
        world.audited("green_ink.refused")[0]
            .target
            .contains("sent back")
    );
}

#[test]
fn a_comment_edited_after_the_agent_asked_again_still_read_the_revision_it_was_made_on() {
    let world = World::new(LISTED);
    let now = unix_now();
    let id = world.ask_at("merge", "PR 42", now - 300.0);
    // Made while revision 1 (PR 42) waited, and said nothing that decides.
    world.comment_at("c-1", "alice-id", "looks fine to me", now - 250.0);
    world.poll();
    world.revise(&id, "PR 43", now - 200.0, now - 190.0);
    // Edited into a command after revision 2 (PR 43) was asked: its creation time is old, its
    // text is new, and its author never read PR 43. The Station saw it as a comment first, so it
    // is not read again as a command.
    world.edit("c-1", "/approve");
    world.poll();
    assert!(matches!(world.status(&id), ApprovalStatus::Pending(_)));
    assert!(world.audited("green_ink.approved").is_empty());
    // One the Station sees for the first time already edited (it was down when it was made) is
    // refused for the revision its creation time names, not read as one for PR 43.
    world.comment_at("c-2", "alice-id", "/approve", now - 250.0);
    world.poll();
    assert!(matches!(world.status(&id), ApprovalStatus::Pending(_)));
    assert!(world.audited("green_ink.approved").is_empty());
    let refused = world.audited("green_ink.refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].target.contains("revision 2 waits now"),
        "{}",
        refused[0].target
    );
}

#[test]
fn a_tracker_clock_ahead_of_the_station_s_cannot_sign_the_revision_it_was_not_made_on() {
    let now = unix_now();
    for (skew, comment_at, signed) in [
        // The default allows 30 s: a comment 10 s after revision 2 was asked may have been
        // written before it, by a clock that runs ahead, and decides nothing.
        ("", now - 40.0, false),
        ("", now - 15.0, true),
        // The instance says how far its tracker's clock can be ahead.
        (", clock_skew_secs = 0", now - 40.0, true),
        (", clock_skew_secs = 120", now - 15.0, false),
    ] {
        let world = World::new(&format!(
            "decisions = {{ approvers = [\"alice-id\"]{skew} }}"
        ));
        let id = world.ask_at("merge", "PR 42", now - 300.0);
        world.revise(&id, "PR 43", now - 100.0, now - 50.0);
        world.comment_at("c-1", "alice-id", "/approve", comment_at);
        world.poll();
        match (world.status(&id), signed) {
            (ApprovalStatus::Decided(approval), true) => {
                assert_eq!(approval.request.revision, 2, "{skew} {comment_at}");
            }
            (ApprovalStatus::Pending(_), false) => {
                let refused = world.audited("green_ink.refused");
                assert_eq!(refused.len(), 1, "{refused:?}");
                assert!(
                    refused[0].target.contains("comment again"),
                    "{}",
                    refused[0].target
                );
            }
            _ => panic!("{skew:?} {comment_at}: signed {signed} did not hold"),
        }
    }
}
