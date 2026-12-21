//! What a charge's harness asks leave to do, with no person attached: judged by the profile in
//! force and the Agent's clearance, every answer audited; a person attached still answers first.

use serde_json::{Value, json};

use super::attach::{Quiet, frame_data, is, read_until};
use super::*;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::policies::EffectivePolicy;
use crate::directorates::registry::store::AuditRecord;
use crate::directorates::section_00::acp::{AcpOptions, AcpRun, PermissionDecider};
use crate::directorates::section_00::hub::{RunHub, RunTarget};
use crate::station::node::host::tests::chosen_for;

const AGENTS: &str = "[agent.M]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n";

/// The audit action of a harness's ask.
const ASKED: &str = "station.host.ask";

/// Every verb of a Station's charge on its host.
const ALL: [&str; 5] = ["exec", "read", "write", "list", "terminal"];

/// What the harness asked that was audited, oldest first.
fn asked(state: &DaemonState) -> Vec<AuditRecord> {
    let mut found = state.intake.list_audit_by_action(ASKED, 100).unwrap();
    found.sort_by(|a, b| a.at.total_cmp(&b.at));
    found
}

fn scope() -> ChargeScope {
    ChargeScope::Station("test".to_owned())
}

/// An agent asks `decider` leave for a tool of `kind` and gets an answer: `yes` or `no`.
fn answer_of(
    decider: Arc<dyn PermissionDecider>,
    (title, kind): (&'static str, &'static str),
    input: Value,
) -> String {
    let outcome = Arc::new(Mutex::new(None));
    let channel = crate::station::acp::testing::tool_agent((title, kind), input, outcome.clone());
    let options = AcpOptions {
        prompt: Some("go".to_owned()),
        decider,
        ..AcpOptions::default()
    };
    let run = AcpRun::connect(channel, options, None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        assert!(Instant::now() < deadline, "the agent's turn never ended");
        if let Some(event) = run.next_event(100).unwrap()
            && event.kind == "completed"
        {
            break;
        }
    }
    let told = outcome.lock().unwrap().clone().expect("it was answered");
    told["outcome"]["optionId"].as_str().unwrap().to_owned()
}

fn shell(decider: Arc<dyn PermissionDecider>, command: &'static str) -> String {
    answer_of(
        decider,
        ("Run a command", "execute"),
        json!({"command": command}),
    )
}

fn station(root: &Path, policy: Option<Arc<EffectivePolicy>>) -> DaemonState {
    let state = test_state(root, "", AGENTS);
    if let Some(policy) = policy {
        state.config.set_effective_policy(policy);
    }
    state
}

#[test]
fn an_unattended_charge_turns_shell_call_is_allowed_under_default_and_audited() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), None);
    let decider = charges::decider(&state, &scope(), "00");
    assert_eq!(shell(decider, "systemctl status ai6"), "yes");
    let records = asked(&state);
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].actor, "charge:station:test");
    for part in [
        "station:test",
        "verb=exec",
        "systemctl status ai6",
        "decision=allowed",
    ] {
        assert!(records[0].target.contains(part), "{part}: {records:?}");
    }
}

#[test]
fn an_unattended_charge_turns_shell_call_is_refused_under_a_profile_that_holds_it_and_audited() {
    let root = tempfile::tempdir().unwrap();
    // A profile a person chose: exec waits for a person, and the file verbs run.
    let held = chosen_for("host", &["read", "write", "list"], &ALL);
    let state = station(root.path(), Some(held));
    let decider = charges::decider(&state, &scope(), "00");
    assert_eq!(shell(decider, "rm -rf /srv/data"), "no");
    let records = asked(&state);
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].actor, "charge:station:test");
    for part in [
        "verb=exec",
        "rm -rf /srv/data",
        "decision=refused",
        "host.unattended",
    ] {
        assert!(records[0].target.contains(part), "{part}: {records:?}");
    }
}

#[test]
fn a_profile_that_does_not_permit_the_verb_refuses_it_naming_its_rule() {
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        Some(chosen_for("host", &["read"], &["read", "list"])),
    );
    let decider = charges::decider(&state, &scope(), "00");
    assert_eq!(shell(decider.clone(), "uname -a"), "no");
    // Reading is what the profile permits.
    assert_eq!(
        answer_of(
            decider,
            ("Read a file", "read"),
            json!({"path": "/etc/hosts"})
        ),
        "yes"
    );
    let records = asked(&state);
    assert_eq!(records.len(), 2, "{records:?}");
    assert!(
        records[0].target.contains("decision=refused"),
        "{records:?}"
    );
    assert!(records[0].target.contains("host.permitted"), "{records:?}");
    assert!(records[1].target.contains("verb=read"), "{records:?}");
    assert!(
        records[1].target.contains("decision=allowed"),
        "{records:?}"
    );
}

#[test]
fn what_a_harness_changes_is_the_write_verb_and_what_it_reads_the_read_verb() {
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        Some(chosen_for("host", &["read", "list"], &ALL)),
    );
    let decider = charges::decider(&state, &scope(), "00");
    for (tool, expected) in [
        (("Edit a file", "edit"), "no"),
        (("Delete a file", "delete"), "no"),
        (("Search the tree", "search"), "yes"),
    ] {
        assert_eq!(
            answer_of(decider.clone(), tool, json!({"path": "/srv/a"})),
            expected,
            "{tool:?}"
        );
    }
    let verbs: Vec<_> = asked(&state)
        .iter()
        .map(|record| record.target.clone())
        .collect();
    assert!(verbs[0].contains("verb=write"), "{verbs:?}");
    assert!(verbs[1].contains("verb=write"), "{verbs:?}");
    assert!(verbs[2].contains("verb=read"), "{verbs:?}");
}

#[test]
fn a_tool_no_verb_covers_is_refused_and_audited_but_the_runs_own_tools_are_allowed() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), None);
    let decider = charges::decider(&state, &scope(), "00");
    assert_eq!(
        answer_of(
            decider.clone(),
            ("Fetch a page", "fetch"),
            json!({"url": "x"})
        ),
        "no"
    );
    assert_eq!(
        answer_of(decider, ("mcp__ai6-cables__board", "other"), json!({})),
        "yes"
    );
    let records = asked(&state);
    assert_eq!(records.len(), 2, "{records:?}");
    assert!(
        records[0].target.contains("decision=refused"),
        "{records:?}"
    );
    assert!(
        records[1].target.contains("decision=allowed"),
        "{records:?}"
    );
}

#[test]
fn a_clearance_that_runs_no_commands_is_refused_one_whatever_the_profile_takes() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), None);
    let decider = charges::decider(&state, &scope(), "desk");
    assert_eq!(shell(decider.clone(), "uname -a"), "no");
    // Its file tools are still the profile's to judge.
    assert_eq!(
        answer_of(decider, ("Edit a file", "edit"), json!({"path": "/srv/a"})),
        "yes"
    );
    let records = asked(&state);
    assert!(
        records[0].target.contains("decision=refused"),
        "{records:?}"
    );
    assert!(records[0].target.contains("desk"), "{records:?}");
}

/// A person attached answers before the profile does, whichever way the profile would go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_attached_persons_answer_wins_over_the_profile() {
    for (held, person_says, expected) in [(true, "allow", "yes"), (false, "refuse", "no")] {
        let root = tempfile::tempdir().unwrap();
        let policy = held.then(|| chosen_for("host", &["read"], &ALL));
        let state = station(root.path(), policy);
        let target = RunTarget::Charge {
            scope: scope().to_string(),
        };
        let room = state.hub.open(&target, Arc::new(Quiet));
        let attachment = state.hub.attach(&target, "c1", "alice", None).unwrap();
        let decider = charges::decider(&state, &scope(), "00");
        let told = tokio::task::spawn_blocking(move || shell(decider, "systemctl restart ai6"));
        let seen = read_until(&attachment.live, "the request", |frame| {
            is(frame, "permission")
        });
        let request = frame_data(seen.last().unwrap())["request"]
            .as_u64()
            .unwrap();
        state
            .hub
            .answer(&target, "c1", "alice", request, person_says)
            .unwrap();
        assert_eq!(told.await.unwrap(), expected, "held: {held}");
        drop(room);
    }
}
