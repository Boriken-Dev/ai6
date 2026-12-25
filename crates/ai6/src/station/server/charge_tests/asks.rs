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

/// A Station whose charge of the Operation `tag` runs on `handler`, under `policy` (the shipped
/// default when none).
fn charge_station(
    root: &Path,
    tag: &str,
    handler: &str,
    policy: Option<Arc<EffectivePolicy>>,
) -> DaemonState {
    let extra = super::Extra {
        handler,
        ..super::Extra::default()
    };
    let state = super::station_with(root, tag, "test", "", "", &extra);
    if let Some(policy) = policy {
        state.config.set_effective_policy(policy);
    }
    state
}

/// The tool each stand-in offers that runs a command.
fn runs_commands(call: &super::Call) -> bool {
    call.tools
        .iter()
        .any(|tool| ["Bash", "PowerShell", "shell"].contains(tool))
}

/// The tool each stand-in offers that changes a file.
fn changes_files(call: &super::Call) -> bool {
    call.tools
        .iter()
        .any(|tool| ["Edit", "Write", "apply_patch"].contains(tool))
}

/// The first start of the charge of `tag`, after its first wake's turn.
async fn first_start(state: &DaemonState, tag: &str) -> super::Call {
    charges::tend(state, false, true).await;
    super::control(state, tag, "first");
    super::tend_until(state, "the first turn", || super::turns(state, tag) == 1).await;
    super::calls(&super::key(tag))
        .into_iter()
        .find(|call| call.how == "start")
        .expect("the first turn started a Run")
}

/// The narrowing records of the harness, which the audit keeps beside the asks it answers.
fn narrowings(state: &DaemonState) -> Vec<AuditRecord> {
    asked(state)
        .into_iter()
        .filter(|record| record.target.contains("decision=narrowed"))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_started_under_a_profile_that_holds_exec_is_offered_no_command_tool() {
    for (tag, handler) in [("n1", "mock-charge-claude"), ("n2", "mock-charge-codex")] {
        // Under the shipped default the Agent's clearance stands and the shell is offered.
        let root = tempfile::tempdir().unwrap();
        let state = charge_station(root.path(), tag, handler, None);
        let start = first_start(&state, tag).await;
        assert_eq!(start.clearance, "00", "{handler}: {start:?}");
        assert!(runs_commands(&start), "{handler}: {start:?}");
        assert!(narrowings(&state).is_empty(), "{:?}", asked(&state));
        charges::close_all(&state).await;

        // Under a profile that holds exec, it is not, and the file tools are.
        let root = tempfile::tempdir().unwrap();
        let held = chosen_for("host", &["read", "write", "list"], &ALL);
        let tag = format!("{tag}h");
        let state = charge_station(root.path(), &tag, handler, Some(held));
        let start = first_start(&state, &tag).await;
        assert_eq!(start.clearance, "desk", "{handler}: {start:?}");
        assert!(!runs_commands(&start), "{handler}: {start:?}");
        let narrowed = narrowings(&state);
        assert_eq!(narrowed.len(), 1, "{:?}", asked(&state));
        for part in ["verb=tool", "exec", "host.unattended", "\"00\"", "\"desk\""] {
            assert!(narrowed[0].target.contains(part), "{part}: {narrowed:?}");
        }
        assert!(narrowed[0].actor.starts_with("charge:operation:"));
        charges::close_all(&state).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_that_holds_write_leaves_the_harness_no_tool_that_changes_a_file_or_runs_one() {
    for (tag, handler) in [("n3", "mock-charge-claude"), ("n4", "mock-charge-codex")] {
        let root = tempfile::tempdir().unwrap();
        let held = chosen_for("host", &["exec", "read", "list"], &ALL);
        let state = charge_station(root.path(), tag, handler, Some(held));
        let start = first_start(&state, tag).await;
        assert_eq!(start.clearance, "read", "{handler}: {start:?}");
        assert!(!changes_files(&start), "{handler}: {start:?}");
        assert!(
            !runs_commands(&start),
            "a command writes: {handler}: {start:?}"
        );
        let narrowed = narrowings(&state);
        assert_eq!(narrowed.len(), 1, "{:?}", asked(&state));
        assert!(narrowed[0].target.contains("write"), "{narrowed:?}");
        charges::close_all(&state).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_profile_is_judged_at_the_next_turn_and_the_harness_resumes_without_a_lost_turn()
{
    for (tag, handler) in [("n5", "mock-charge-claude"), ("n6", "mock-charge-codex")] {
        let root = tempfile::tempdir().unwrap();
        let state = charge_station(root.path(), tag, handler, None);
        let shipped = state.config.effective_policy();
        let first = first_start(&state, tag).await;
        assert!(runs_commands(&first), "{first:?}");

        // The profile now holds exec: the next turn opens the harness again, on the same Run.
        state
            .config
            .set_effective_policy(chosen_for("host", &["read", "write", "list"], &ALL));
        super::control(&state, tag, "second");
        super::tend_until(&state, "the second turn", || super::turns(&state, tag) == 2).await;
        let all = super::calls(&super::key(tag));
        let hows: Vec<&str> = all.iter().map(|call| call.how).collect();
        assert_eq!(hows, ["start", "resume"], "{handler}: {all:?}");
        assert_eq!(all[1].run, first.run, "the conversation is kept");
        assert_eq!(all[1].clearance, "desk");
        assert!(!runs_commands(&all[1]), "{:?}", all[1]);
        assert!(all[1].text.contains("second"), "the wake is its message");
        let logged = super::record(&state, tag).logbook;
        assert!(
            logged.iter().any(|entry| entry.kind == "reopened"),
            "{logged:?}"
        );
        assert_eq!(narrowings(&state).len(), 1);

        // Nothing changed: the harness is kept, not opened again, and nothing is recorded again.
        super::control(&state, tag, "third");
        super::tend_until(&state, "the third turn", || super::turns(&state, tag) == 3).await;
        let hows: Vec<&str> = super::calls(&super::key(tag))
            .iter()
            .map(|call| call.how)
            .collect();
        assert_eq!(hows, ["start", "resume", "message"], "{handler}");
        assert_eq!(narrowings(&state).len(), 1);

        // The profile takes exec again: the shell comes back at the next turn.
        state.config.set_effective_policy(shipped);
        super::control(&state, tag, "fourth");
        super::tend_until(&state, "the fourth turn", || super::turns(&state, tag) == 4).await;
        let all = super::calls(&super::key(tag));
        let last = all.last().unwrap();
        assert_eq!(
            (last.how, last.clearance.as_str()),
            ("resume", "00"),
            "{all:?}"
        );
        assert!(runs_commands(last), "{last:?}");
        assert_eq!(last.run, first.run);
        charges::close_all(&state).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_forwards_its_asks_keeps_its_agents_clearance_and_the_decider_judges_it() {
    let root = tempfile::tempdir().unwrap();
    let held = chosen_for("host", &["read", "write", "list"], &ALL);
    let state = charge_station(root.path(), "n7", "mock-charge-asking", Some(held));
    let start = first_start(&state, "n7").await;
    assert_eq!(start.clearance, "00", "{start:?}");
    assert!(narrowings(&state).is_empty(), "{:?}", asked(&state));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_cannot_be_held_to_reading_still_goes_without_commands() {
    let root = tempfile::tempdir().unwrap();
    let held = chosen_for("host", &["read", "list"], &ALL);
    let state = charge_station(root.path(), "n8d", "mock-charge-desk", Some(held));
    assert_eq!(first_start(&state, "n8d").await.clearance, "desk");
    let told = narrowings(&state);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(!told[0].target.contains("write"), "{told:?}");
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_can_be_held_to_one_of_the_narrower_clearances_is_not_opened_again_at_every_turn()
 {
    let root = tempfile::tempdir().unwrap();
    let held = chosen_for("host", &["read", "write", "list"], &ALL);
    let state = charge_station(root.path(), "n8", "mock-charge-desk", Some(held));
    assert_eq!(first_start(&state, "n8").await.clearance, "desk");
    for turn in 2..=4 {
        super::control(&state, "n8", "again");
        super::tend_until(&state, "the next turn", || {
            super::turns(&state, "n8") == turn
        })
        .await;
    }
    let hows: Vec<&str> = super::calls(&super::key("n8"))
        .iter()
        .map(|call| call.how)
        .collect();
    assert_eq!(hows, ["start", "message", "message", "message"]);
    assert_eq!(narrowings(&state).len(), 1);
    charges::close_all(&state).await;
}

/// The policy `using` of the shipped profiles and a record's own `lab`, which starts from
/// `default` and changes no rule on the host.
fn policy_named(using: &str) -> Arc<EffectivePolicy> {
    use crate::directorates::m::policies::{Install, PoliciesRecord, PolicyLayers, PolicyRecord};
    let mut record = PoliciesRecord {
        using: using.to_owned(),
        ..PoliciesRecord::default()
    };
    if using == "lab" {
        let lab = PolicyRecord {
            base: Some("default".to_owned()),
            ..PolicyRecord::default()
        };
        record.policy.insert("lab".to_owned(), lab);
    }
    let layers = PolicyLayers::new(Install::shipped().unwrap().clone(), None, record).unwrap();
    Arc::new(layers.effective().unwrap())
}

/// M's charge and a Station's charge, on a Claude-shaped and a Codex-shaped harness, are offered
/// every tool their Agent's clearance gives under each shipped profile and under a record's own
/// profile made from the default.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_and_a_stations_charge_are_offered_every_tool_under_the_shipped_profiles() {
    let _one = super::station::M_CHARGE.lock().await;
    let m_key = charges::run_key(&ChargeScope::M);
    let mut case = 0;
    for using in ["default", "lab", "attended", "open"] {
        for (handler, tools) in [
            (
                "mock-charge-claude",
                &[
                    "Read",
                    "Glob",
                    "Grep",
                    "Bash",
                    "PowerShell",
                    "Edit",
                    "Write",
                ][..],
            ),
            ("mock-charge-codex", &["shell", "apply_patch"][..]),
        ] {
            case += 1;
            let (tag, station) = (format!("all{case}"), format!("all-{case}"));
            let station_key = super::station::station_key(&station);
            let agent = |id: String| {
                format!(
                    "[agent.{id}]\nhandler = \"{handler}\"\nclearance = \"00\"\n\
                     [agent.{id}.env]\nMOCK_CHARGE = \"1\"\n"
                )
            };
            let agents = agent(format!("s{tag}")) + &agent(format!("m{tag}"));
            let settings = format!(
                "wake_every = \"none\"\n\
                 [charge.\"station:{station}\"]\nagent = \"s{tag}\"\nwake_every = \"none\"\n\
                 [charge.m]\nagent = \"m{tag}\"\nwake_every = \"none\"\n"
            );
            let root = tempfile::tempdir().unwrap();
            let extra = super::Extra {
                agents: &agents,
                ..super::Extra::default()
            };
            let state = super::station_with(root.path(), &tag, &station, &settings, "", &extra);
            state.config.set_effective_policy(policy_named(using));
            super::forget_calls(&m_key);
            charges::tend(&state, true, true).await;
            let station_scope = format!("station:{station}");
            super::station::wake(&state, "m", "go");
            super::station::wake(&state, &station_scope, "go");
            let deadline = Instant::now() + Duration::from_secs(90);
            while super::calls(&m_key).is_empty() || super::calls(&station_key).is_empty() {
                assert!(Instant::now() < deadline, "{using} {handler}: no start");
                charges::tend(&state, true, true).await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            for key in [&m_key, &station_key] {
                let start = &super::calls(key)[0];
                assert_eq!(start.how, "start");
                assert_eq!(start.clearance, "00", "{using} {handler}: {start:?}");
                assert_eq!(start.tools, tools, "{using} {handler}: {start:?}");
            }
            assert!(narrowings(&state).is_empty(), "{using} {handler}");
            charges::close_all(&state).await;
            super::forget_calls(&m_key);
        }
    }
}
