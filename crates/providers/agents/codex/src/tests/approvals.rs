//! The approvals Codex asks for, and what answers them.

use super::*;

/// A gate that holds every governed step until an approval in `approved` covers it, as
/// the Station answers through `check_approval`.
/// A repository where every name is a branch and nothing is configured.
struct Branches;

impl ai6::directorates::m::approvals::Repository for Branches {
    fn full_name(
        &self,
        _at: &ai6::directorates::m::approvals::GitContext,
        name: &str,
    ) -> Result<Option<String>, String> {
        Ok(Some(format!("refs/heads/{name}")))
    }

    fn config(
        &self,
        _at: &ai6::directorates::m::approvals::GitContext,
        _key: &str,
    ) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
}

fn approvals_gate(approved: Arc<Mutex<Vec<ai6::ActionScope>>>) -> Option<Gate> {
    Some(Arc::new(move |command, _cwd| {
        match ai6::classify(command, &Branches, 4) {
            Err(reason) => GateVerdict::Hold(reason),
            Ok(steps) => {
                let approved = approved.lock().unwrap();
                match steps
                    .iter()
                    .find(|step| !approved.iter().any(|approval| approval.covers(step)))
                {
                    None => GateVerdict::Allow,
                    Some(step) => GateVerdict::Hold(format!(
                        "call request_approval with kind {} and target {}",
                        step.kind, step.target
                    )),
                }
            }
        }
    }))
}

fn texts_until_completed(run: &Object<dyn AgentSession>) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut texts = Vec::new();
    while Instant::now() < deadline {
        if let Some(event) = run.next_event(1_000).unwrap() {
            if event.kind == "completed" {
                return texts;
            }
            texts.extend(event.text);
        }
    }
    panic!("fake Codex did not complete the turn: {texts:?}")
}

#[test]
fn a_governed_command_is_declined_until_green_ink_covers_it() {
    let approved = Arc::new(Mutex::new(Vec::new()));
    let handler = CodexHandler::try_from(CodexConfig {
        executable: "codex-gate-fixture".to_owned(),
        ..CodexConfig::default()
    })
    .unwrap();
    let run = handler
        .start_gated(
            AgentStart {
                mission_id: "mission-gate".parse().unwrap(),
                agent_id: "007".to_owned(),
                prompt: "run: git push origin main".to_owned(),
                initial_context: Vec::new(),
                working_directory: std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                clearance: "field".to_owned(),
                environment: BTreeMap::from([(
                    "CODEX_FIXTURE_THREAD_ID".to_owned(),
                    "codex-gate-thread".to_owned(),
                )]),
                model: None,
                effort: None,
                max_cost_micro_usd: None,
                project_settings: false,
                project_mcp: false,
                answer_only: false,
                assistant: None,
                overlays: Default::default(),
                loadout: Default::default(),
                web: Default::default(),
                ledger: None,
                cache_lifetime: Default::default(),
            },
            ProcessTerminal::new().into_object(),
            approvals_gate(approved.clone()),
        )
        .unwrap();

    let declined = texts_until_completed(&run);
    assert_eq!(declined[0], "decision: decline", "{declined:?}");
    assert!(
        declined[1].starts_with("steered: ")
            && declined[1].contains("request_approval")
            && declined[1].contains("origin:refs/heads/main"),
        "the Agent is told why: {declined:?}"
    );

    approved
        .lock()
        .unwrap()
        .push(ai6::ActionScope::try_new("push", "origin:main").unwrap());
    run.send_message(AgentMessage {
        text: "run: git push origin main".to_owned(),
    })
    .unwrap();
    assert_eq!(texts_until_completed(&run), ["decision: accept"]);

    run.send_message(AgentMessage {
        text: "run: cargo test --workspace".to_owned(),
    })
    .unwrap();
    assert_eq!(texts_until_completed(&run), ["decision: accept"]);

    // The gate cannot see what these run, so they are declined and the Agent told why.
    for (text, why) in [
        ("stdin: git push origin main", "input to a running command"),
        ("nameless", "names no command"),
    ] {
        run.send_message(AgentMessage {
            text: text.to_owned(),
        })
        .unwrap();
        let declined = texts_until_completed(&run);
        assert_eq!(declined[0], "decision: decline", "{text}: {declined:?}");
        assert!(declined[1].contains(why), "{text}: {declined:?}");
    }
    run.close().unwrap();
}

/// What a gated run answers to `stream`: the decision written back, and the events.
fn answered(stream: &[u8]) -> (Value, Vec<AgentEvent>) {
    let (run, writes) = scripted_run(
        stream,
        "/work",
        approvals_gate(Arc::new(Mutex::new(Vec::new()))),
        None,
    );
    let events = events_until_quiet(&run);
    let (decision, _) = written_decision(&writes).expect("the approval was answered");
    (decision, events)
}

#[test]
fn an_approval_is_declined_unless_read_as_written_after_its_item_started() {
    let declined_event = |events: &[AgentEvent]| {
        events
            .iter()
            .find(|event| event.kind == "declined")
            .and_then(|event| event.text.clone())
    };
    let whole = format!(
        "{}\r\n{}\r\n",
        started("cargo test"),
        approval("cargo test")
    );
    let (decision, events) = answered(whole.as_bytes());
    assert_eq!(decision, "accept", "{events:?}");

    let (decision, events) = answered(format!("{}\r\n", approval("cargo test")).as_bytes());
    assert_eq!(decision, "decline");
    assert!(
        declined_event(&events)
            .unwrap()
            .contains("no command execution item")
    );

    let other = format!(
        "{}\r\n{}\r\n",
        started("cargo build"),
        approval("cargo test")
    );
    assert_eq!(answered(other.as_bytes()).0, "decline", "another command");

    let line = approval("cargo test");
    let (head, tail) = line.split_at(line.find("cargo").unwrap());
    let broken = format!(
        "{}\r\n{head}\r\n\x1b[23;80H{tail}\r\n",
        started("cargo test")
    );
    let (decision, events) = answered(broken.as_bytes());
    assert_eq!(decision, "decline", "a line the terminal broke");
    assert!(declined_event(&events).unwrap().contains("rebuilt"));

    let inside = format!("{}\r\n{head}\x1b[?25l{tail}\r\n", started("cargo test"));
    assert_eq!(
        answered(inside.as_bytes()).0,
        "decline",
        "a control other than colour inside the line"
    );
    let colour = format!("{}\r\n{head}\x1b[0m{tail}\r\n", started("cargo test"));
    assert_eq!(answered(colour.as_bytes()).0, "accept", "colour alone");
}

/// What a gated run working in `directory` answers to `stream`, and what it told the turn.
fn answered_in(directory: &Path, stream: &str) -> (Value, String) {
    let (run, writes) = scripted_run(
        stream.as_bytes(),
        &directory.to_string_lossy(),
        approvals_gate(Arc::new(Mutex::new(Vec::new()))),
        None,
    );
    let _ = events_until_quiet(&run);
    written_decision(&writes).expect("the file change was answered, not left waiting")
}

#[test]
fn a_file_change_inside_the_working_directory_is_accepted_and_any_other_declined() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    std::fs::create_dir_all(work.join("notes")).unwrap();
    let path = |path: &Path| path.to_string_lossy().into_owned();

    let (decision, written) = answered_in(
        &work,
        &file_change(&path(&work.join("notes").join("p.md")), Value::Null),
    );
    assert_eq!(decision, "accept", "{written}");
    assert!(!written.contains("turn/steer"), "{written}");
    let (decision, _) = answered_in(
        &work,
        &file_change(
            &path(&work.join("new").join("deep").join("p.md")),
            Value::Null,
        ),
    );
    assert_eq!(decision, "accept", "a directory the change makes");

    for (why, stream) in [
        (
            "outside",
            file_change(&path(&root.path().join("outside.md")), Value::Null),
        ),
        (
            "climbing out",
            file_change(&format!("{}/../outside.md", path(&work)), Value::Null),
        ),
        (
            "a wider root",
            file_change(&path(&work.join("p.md")), json!(path(root.path()))),
        ),
    ] {
        let (decision, written) = answered_in(&work, &stream);
        assert_eq!(decision, "decline", "{why}");
        assert!(written.contains("turn/steer"), "{why}: the Agent is told");
    }

    let unseen = json!({"method": FILE_APPROVAL, "id": 0, "params": {
        "threadId": "t", "turnId": "u", "itemId": "never-started",
        "reason": null, "grantRoot": null}});
    let (decision, _) = answered_in(&work, &format!("{unseen}\r\n"));
    assert_eq!(decision, "decline", "no item started");
}

/// A loadout whose sandbox writes only in the worktree and has no network.
fn sandboxed_loadout() -> RunLoadout {
    RunLoadout {
        sandbox: Some(ai6::directorates::section_00::loadout::LoadoutSandbox {
            name: "tight".to_owned(),
            read_write: vec!["$WORKTREE".to_owned()],
            read_only: Vec::new(),
            network: Vec::new(),
        }),
        ..RunLoadout::default()
    }
}

/// What a gated run of `config` with `loadout` answers to `stream`: the decision, what was
/// written back, and the events.
fn answered_under(
    config: &CodexConfig,
    loadout: &RunLoadout,
    stream: &str,
    directory: &str,
) -> (Value, String, Vec<AgentEvent>) {
    let (run, writes) = scripted_run_under(
        stream.as_bytes(),
        directory,
        approvals_gate(Arc::new(Mutex::new(Vec::new()))),
        None,
        config.refuses_escalation(loadout),
    );
    let events = events_until_quiet(&run);
    let (decision, written) = written_decision(&writes).expect("the approval was answered");
    (decision, written, events)
}

#[test]
fn an_escalation_under_a_loadout_sandbox_is_declined_by_default() {
    let config = CodexConfig::default();
    assert_eq!(
        config.escalation_under_sandbox,
        EscalationUnderSandbox::Refuse
    );
    assert!(!config.refuses_escalation(&RunLoadout::default()));

    let command = format!(
        "{}\r\n{}\r\n",
        started("cargo test"),
        approval("cargo test")
    );
    let (decision, written, events) =
        answered_under(&config, &RunLoadout::default(), &command, "/work");
    assert_eq!(decision, "accept", "no sandbox: green ink decides");
    assert!(
        events
            .iter()
            .all(|event| event.kind != "codex.escalation_declined")
    );
    assert!(!written.contains("turn/steer"), "{written}");

    let (decision, written, events) =
        answered_under(&config, &sandboxed_loadout(), &command, "/work");
    assert_eq!(decision, "decline", "a command green ink would allow");
    let recorded = events
        .iter()
        .find(|event| event.kind == "codex.escalation_declined")
        .and_then(|event| event.text.clone())
        .expect("the timeline records the declined escalation");
    assert!(recorded.contains("cargo test"), "{recorded}");
    assert!(
        written.contains("turn/steer"),
        "the Agent is told: {written}"
    );

    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let inside = work.join("p.md").to_string_lossy().into_owned();
    let change = file_change(&inside, Value::Null);
    let directory = work.to_string_lossy().into_owned();
    let (decision, _, _) = answered_under(&config, &RunLoadout::default(), &change, &directory);
    assert_eq!(
        decision, "accept",
        "no sandbox: an edit inside the directory"
    );
    let (decision, _, events) =
        answered_under(&config, &sandboxed_loadout(), &change, &directory);
    assert_eq!(decision, "decline", "a file change under the sandbox");
    assert!(events.iter().any(|event| {
        event.kind == "codex.escalation_declined"
            && event
                .text
                .as_deref()
                .is_some_and(|text| text.contains("p.md"))
    }));
}

#[test]
fn escalation_under_sandbox_allow_asks_green_ink() {
    let config = CodexConfig {
        escalation_under_sandbox: EscalationUnderSandbox::Allow,
        ..CodexConfig::default()
    };
    assert!(!config.refuses_escalation(&sandboxed_loadout()));
    let allowed = format!(
        "{}\r\n{}\r\n",
        started("cargo test"),
        approval("cargo test")
    );
    let (decision, _, events) =
        answered_under(&config, &sandboxed_loadout(), &allowed, "/work");
    assert_eq!(decision, "accept", "green ink allows it");
    assert!(
        events
            .iter()
            .all(|event| event.kind != "codex.escalation_declined")
    );

    let push = format!(
        "{}\r\n{}\r\n",
        started("git push origin main"),
        approval("git push origin main")
    );
    let (decision, written, events) =
        answered_under(&config, &sandboxed_loadout(), &push, "/work");
    assert_eq!(
        decision, "decline",
        "green ink holds a push it has no approval for"
    );
    assert!(
        written.contains("request_approval"),
        "green ink was asked: {written}"
    );
    assert!(
        events
            .iter()
            .all(|event| event.kind != "codex.escalation_declined")
    );
}

#[test]
fn a_thread_held_to_its_plan_changes_no_file_and_one_at_desk_or_field_may() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let inside = file_change(&work.join("p.md").to_string_lossy(), Value::Null);
    let answered = |reads_only: bool| {
        let (run, writes) = scripted_run(
            inside.as_bytes(),
            &work.to_string_lossy(),
            None,
            restriction(false, None, Some(&BTreeMap::new()), reads_only),
        );
        let events = events_until_quiet(&run);
        (written_decision(&writes).map(|written| written.0), events)
    };
    let (decision, events) = answered(true);
    assert_ne!(decision, Some(json!("accept")), "{events:?}");
    assert!(
        events.iter().any(|event| event.kind == "failed"),
        "a patch ends a thread held to its plan: {events:?}"
    );
    assert_eq!(
        answered(false).0,
        Some(json!("accept")),
        "after the pass it may"
    );
    assert!(
        held_to_desk(ai6::READ_CLEARANCE, false, None),
        "and it never runs a command"
    );
}

#[test]
fn a_gated_run_asks_before_every_untrusted_command() {
    let cable = std::collections::BTreeMap::from([
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:1/mcp".to_owned(),
        ),
        ("AI6_CABLE_MCP_TOKEN".to_owned(), "token".to_owned()),
    ]);
    let mut params = ThreadPolicy::default();
    set_approval_policy(&mut params, &cable, false, Scripts::None, false);
    assert_eq!(params.approval_policy, Some("untrusted"));

    let mut params = ThreadPolicy::default();
    set_approval_policy(&mut params, &cable, true, Scripts::None, false);
    assert_eq!(
        params.sandbox,
        Some("read-only"),
        "answer-only wins over the gate"
    );
    assert_eq!(params.approval_policy, Some("never"));
    assert_eq!(
        params.config,
        Some(ThreadConfig {
            web_search: "disabled"
        })
    );

    let mut remote = cable.clone();
    remote.insert(
        "AI6_THEATER_MCP_URL".to_owned(),
        "http://127.0.0.1:2/mcp".to_owned(),
    );
    remote.insert("AI6_THEATER_MCP_TOKEN".to_owned(), "theater".to_owned());
    let mut params = ThreadPolicy::default();
    set_approval_policy(&mut params, &remote, false, Scripts::None, false);
    assert_eq!(
        params.approval_policy,
        Some("never"),
        "the Station gates the Theater tools"
    );

    let mut params = ThreadPolicy::default();
    set_approval_policy(
        &mut params,
        &std::collections::BTreeMap::new(),
        false,
        Scripts::None,
        false,
    );
    assert_eq!(
        params,
        ThreadPolicy::default(),
        "no gate, Codex's own policy"
    );
}
